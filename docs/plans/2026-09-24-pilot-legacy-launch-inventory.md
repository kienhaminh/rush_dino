# Legacy launch inventory for the orchestration pilot

Implementation reference for [#37](https://github.com/kienhaminh/rush_dino/issues/37)
and the activation interlock in [#39](https://github.com/kienhaminh/rush_dino/issues/39).
The inventory below records the original launch paths; the final section records
the #39 fences and corrections verified against the compiled server.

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
4. Consider the existing optional KG backfill hook (HMAC now resolves before step 1).
5. Refresh the provider engine synchronously. `AgentEngine::new` starts its own
   kanban and inbox dispatchers.
6. Spawn MCP registration and main-session initialization.

Shared resources are now allocated before step 1. No asynchronous operation or
worker launch was moved across these steps. Recovery is still asynchronous:
there is no new recovery-before-dispatch guarantee. The KG hook still precedes
initial provider refresh, so it ordinarily has no gateway to backfill. HMAC setup now fails before legacy workers start, as introduced by #38.
The legacy sequence remains unchanged when exclusive pilot mode is off.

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

## Exclusive activation fences (#39)

`build_app` validates auth/mode, constructs the orchestration service and acquires
OS-held home/database locks before constructing/starting legacy services. Current
normal instances use shared locks; pilot instances require exclusive ownership.
The service reads legacy drain evidence before any generic reconciliation.
A contending or unresolved pilot remains inspectable but never starts legacy
workers or clears its execution fence.

`RuntimeState` retains the orchestration service (and lock lifetime) and supplies
an immutable execution policy to every rebuilt engine. `AgentEngine::new` skips
kanban/inbox dispatchers. Server startup suppresses cron, recovery, MCP discovery,
external gateway adapters, KG backfill and asset sync. Webchat/inference remains
possible with all legacy tools wrapped by the blocked `ToolRegistry`, including
late registrations and delegated session pools.

Engine workflow and cron entry points, workflow-runner dispatch/script launch,
workflow and cron tools, and team/agent mutation seams reject before persistence
or execution. `LocalSystemBroker::execute_shell` checks before approval/spawn.
HTTP guards additionally cover direct file/source/agent/skill changes, team
handoffs, config/provider changes, manual KG backfill, gateway restart and binary
upgrade/restart. Normal mode retains its existing execution paths.

Two corrections to the original inventory: `routes/acp.rs` is not registered in
`routes/mod.rs` or the router, and no ACP manager is held by AppState. No native ACP
launch is reachable through this server; this ticket does not activate dormant
code. Existing ACP table rows, if found, block pilot activation because prompt
completion does not prove process exit. MCP registration uses HTTP discovery,
not stdio process launch; it is still suppressed to avoid background calls.

Verification lives in `server/tests/pilot_activation.rs` (real-process ownership,
restart, signed HTTP fences and preserved recovery evidence), activation drain
unit tests, broker sentinel tests, and the agent's tool/workflow/team/dispatcher
regressions. No Work lifecycle or coding executor is introduced here.
