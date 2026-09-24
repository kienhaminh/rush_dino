# Legacy launch inventory for the orchestration pilot

Implementation reference for [#37](https://github.com/kienhaminh/rush_dino/issues/37)
and the activation interlock in [#39](https://github.com/kienhaminh/rush_dino/issues/39).
This inventory does not assert that these paths are fenced yet.

## Composition and startup

`build_app` constructs `startup::ServerServices`, consumes it once with `start`,
then attaches the resulting `AppState` to the router. The constructor creates
provider-independent resources without resolving credentials or starting tasks.
Those resources survive `refresh_engine_provider`; provider reload replaces the
engine inside the same `RuntimeState`.

The legacy launch order is preserved:

1. Spawn `AgentRuntime::reconcile_incomplete_runs` asynchronously.
2. Spawn `cron_runtime::spawn_cron_runtime` (checks the current engine handle).
3. Seed/register gateway adapters and start the gateway router/adapters.
4. Resolve HMAC state; consider the existing optional KG backfill hook.
5. Refresh the provider engine synchronously. `AgentEngine::new` starts its own
   kanban and inbox dispatchers.
6. Spawn MCP registration and main-session initialization.

Shared resources are now allocated before step 1. No asynchronous operation or
worker launch was moved across these steps. Recovery is still asynchronous:
there is no new recovery-before-dispatch guarantee. The KG hook still precedes
initial provider refresh, so it ordinarily has no gateway to backfill. Invalid
HMAC setup still fails after gateway startup. These are existing behaviors, not
pilot guarantees introduced by this refactor.

Engine construction/reload still owns the legacy kanban/inbox loops. The pilot
interlock must suppress those constructor effects as well as server startup;
guarding `build_app` alone is insufficient. This ticket does not migrate legacy
worker ownership or repair their lifetime semantics.

## Entry points to fence before exclusive activation

| Surface | Path to execution | Interlock obligation |
|---|---|---|
| Workflow HTTP | `server/src/routes/workflows.rs::start_workflow_run` → `agent/src/engine_workflows.rs::start_workflow_run` → runner | Reject before creating a legacy run or runtime projection. |
| Workflow tool | `agent/src/tools/run_workflow.rs::execute` → `WorkflowManager::create_run` → `WorkflowRunner::spawn_run` | Direct path bypasses the engine start method; guard separately. |
| Scheduled/operator cron | `server/src/cron_runtime.rs` and cron HTTP → `agent/src/engine_cron.rs::run_cron_job` | Suppress the polling worker and guard manual execution (workflow and agent-turn payloads). |
| Cron tool | `agent/src/tools/cron_tools.rs::cron_manage_tool`, run-now operation | Creates/registers/spawns a workflow directly; also supports agent-turn execution. Guard both. |
| Team/kanban/inbox | team HTTP and `agent/src/team_ops.rs` persist assignments; tools such as `agent_inbox` enqueue work; `AgentEngine::new` starts `KanbanDispatcher` and `InboxDispatcher` | Reject effect-producing assignments/handoffs and suppress both background consumers, including on provider reload. Preserve read-only status. |
| ACP | `server/src/routes/acp.rs` → `acp/src/coding_agent_manager.rs::spawn_session` → native process | Guard before the active-session record and process spawn; this is not the qualified pilot adapter. |
| Workflow script | `agent/src/workflow_runner.rs::execute_script_step` → `sh -c` | Guard actual launch as well as upstream route/tool calls. |
| Generic shell | agent shell tool → `server/src/system_broker.rs::LocalSystemBroker` → `sh` | Guard the broker boundary; ordinary chat/gateway/MCP callers must not bypass it. |
| Other side-effect tools | `agent/src/engine_deps.rs` registers file mutation, browser, nested agent, cron, workflow and MCP tools | Audit the registered tool surface; shell-only restrictions do not prevent writes or delegated effects. |
| Gateway/chat/run ingress | gateway router, chat/WebSocket/AG-UI/session/run HTTP → engine/ReAct | Inference/status may remain, but all effect-producing tools need the same interlock. |

Before activation, acquire the OS-held data-directory ownership lock and inspect
active/unresolved legacy execution. Generic `runtime_runs` reconciliation is
legacy-only; pilot IDs must never be inserted there. A route flag, PID file or
workspace path check alone does not establish exclusive execution.

## Regression seam

`server/tests/support/mod.rs` builds a real temp-home application with SQLx
migrations and caller-supplied fixture profiles/credentials. `system_smoke` and
`ws_chat_overrides` keep using production `build_app`; no mock composition or
external provider is required to construct the test application.
