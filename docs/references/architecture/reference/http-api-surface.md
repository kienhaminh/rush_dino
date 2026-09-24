---
title: "HTTP API Surface"
summary: "Exact current server route surface grouped by domain, with handler ownership and CRUD relevance."
read_when:
  - You need to confirm endpoint availability before implementing UI or tools
  - You need to patch API behavior and locate owning module
  - You need current-state route truth for CRUD analysis
---

# HTTP API Surface

Route registration source: `crates/server/src/lib.rs`

## Core chat and transport

| Method | Route | Handler owner |
|---|---|---|
| `GET` | `/healthz` | `routes/health.rs` |
| `POST` | `/api/chat` | `routes/chat.rs` |
| `GET` | `/api/ws/chat` | `ws.rs` |

## Runtime, sessions, and logs

| Method | Route | Handler owner |
|---|---|---|
| `GET` | `/api/conversations` | `routes/conversations.rs` |
| `GET` | `/api/conversations/:id` | `routes/conversations.rs` |
| `DELETE` | `/api/conversations/:id` | `routes/conversations.rs` |
| `GET` | `/api/sessions` | `routes/sessions.rs` |
| `GET` | `/api/sessions/:id/runs` | `routes/runs.rs` |
| `GET` | `/api/runs` | `routes/runs.rs` |
| `POST` | `/api/runs` | `routes/runs.rs` |
| `GET` | `/api/runs/:id` | `routes/runs.rs` |
| `POST` | `/api/runs/:id/abort` | `routes/runs.rs` |
| `GET` | `/api/runs/:id/wait` | `routes/runs.rs` |
| `GET` | `/api/logs` | `routes/logs.rs` |
| `GET` | `/api/usage/metrics` | `routes/usage_metrics.rs` |

## Gateway admin and channel operations

| Method | Route | Handler owner |
|---|---|---|
| `GET` | `/api/gateway/summary` | `routes/gateway.rs` |
| `GET` | `/api/gateway/adapters` | `routes/gateway.rs` |
| `GET` | `/api/gateway/sessions` | `routes/gateway.rs` |
| `POST` | `/api/gateway/adapters/:channel/restart` | `routes/gateway.rs` |
| `POST` | `/api/gateway/sessions/:id/reset` | `routes/gateway.rs` |

## Agents and agent progress

| Method | Route | Handler owner |
|---|---|---|
| `GET` | `/api/agents` | `routes/agents.rs` |
| `DELETE` | `/api/agents/:id` | `routes/agents.rs` |
| `GET` | `/api/agents/progress` | `routes/agent_progress.rs` |
| `GET` | `/api/agents/:id/runtime` | `routes/agents.rs` |
| `PATCH` | `/api/agents/:id/files/:filename` | `routes/agents.rs` |

## Workflows

| Method | Route | Handler owner |
|---|---|---|
| `GET` | `/api/workflows` | `routes/workflows.rs` |
| `POST` | `/api/workflows` | `routes/workflows.rs` |
| `GET` | `/api/workflows/:id` | `routes/workflows.rs` |
| `PATCH` | `/api/workflows/:id` | `routes/workflows.rs` |
| `DELETE` | `/api/workflows/:id` | `routes/workflows.rs` |
| `GET` | `/api/workflows/:id/runs` | `routes/workflows.rs` |
| `POST` | `/api/workflows/:id/runs` | `routes/workflows.rs` |
| `GET` | `/api/workflow-runs/:run_id` | `routes/workflows.rs` |

## Knowledge graph and document ingest

| Method | Route | Handler owner |
|---|---|---|
| `POST` | `/api/documents/ingest` | `routes/documents.rs` |
| `GET` | `/api/graph/search` | `routes/graph.rs` |
| `GET` | `/api/graph/facts` | `routes/graph.rs` |
| `GET` | `/api/graph/node/:id` | `routes/graph.rs` |
| `GET` | `/api/graph/stats` | `routes/graph.rs` |
| `POST` | `/api/graph/backfill` | `routes/graph.rs` |

## Operations, diagnostics, and approvals

| Method | Route | Handler owner |
|---|---|---|
| `GET` | `/api/system/summary` | `routes/system.rs` |
| `GET` | `/api/system/doctor` | `routes/system.rs` |
| `GET` | `/api/approvals` | `routes/approval.rs` |
| `GET` | `/api/approval/:request_id` | `routes/approval.rs` |
| `POST` | `/api/approval/:request_id` | `routes/approval.rs` |

## Files, skills, config, and providers

| Method | Route | Handler owner |
|---|---|---|
| `POST` | `/api/files` | `routes/files.rs` |
| `GET` | `/api/skills` | `routes/skills.rs` |
| `POST` | `/api/skills` | `routes/skills.rs` |
| `DELETE` | `/api/skills/:name` | `routes/skills.rs` |
| `GET` | `/api/config` | `routes/config.rs` |
| `PATCH` | `/api/config` | `routes/config.rs` |
| `GET` | `/api/credentials` | `routes/config.rs` |
| `PATCH` | `/api/credentials` | `routes/config.rs` |
| `GET` | `/api/profiles` | `routes/providers.rs` |
| `POST` | `/api/profiles` | `routes/providers.rs` |
| `PUT` | `/api/profiles/:id` | `routes/providers.rs` |
| `DELETE` | `/api/profiles/:id` | `routes/providers.rs` |
| `GET` | `/api/providers/:profile_id/models` | `routes/providers.rs` |
| `GET` | `/api/providers/:profile_id/verify` | `routes/providers.rs` |
| `POST` | `/api/providers/:profile_id/connect-oauth` | `routes/providers.rs` |

The models endpoint preserves its JSON array response and labels it with the
`X-RushDino-Model-Source: static_catalog` and
`X-RushDino-Remote-Verified: false` headers. The list is local catalog metadata;
both headers are exposed through CORS to allowed browser origins.
The lookup does not validate saved credentials, contact a provider, or establish that a
model is enabled for an account. A configured default model is likewise not
proof of remote access.

The verify endpoint currently reports `ok: false`,
`source: "static_catalog"`, `verification: "not_performed"`, and
`remoteVerified: false`. Its `modelCount` is the number of local catalog entries
for the profile's provider and authentication mode. It performs no provider
request or credential refresh, so it must not be treated as execution
readiness. Viewing profile settings does not trigger an inference request.

## CRUD relevance notes

- First-class delete endpoints now exist for conversations, workflows, profiles, skills, and agents.
- First-class run lifecycle routes now exist for create/list/detail/abort/wait.
- Bounded admin file mutations now exist for managed `agents/*` and `skills/*` roots via `POST /api/files`.
- Agent file update endpoint remains patch-only and supports both template and workspace files.
- Gateway now has first-class operator endpoints for adapter status, adapter restart, channel session inspection, and per-session reset from the UI.

Last verified: 2026-03-07

## Orchestration setup

`GET /api/orchestration/profiles` and `GET /api/orchestration/status` require a
verified HMAC operator, including when the inference engine is unavailable.
They expose sanitized startup metadata and exclusive activation status; connection
readiness remains `not_probed` and Work dispatch remains unavailable. Both pilot
flags false reports `setup_only`; enabled/exclusive together requires OS ownership
and clean legacy drain checks. A blocked activation stays inspectable with legacy
execution fenced. Invalid setup returns a typed 422 response. Operator
identity is persisted independently of the API secret. Pilot configuration changes
and active-control secret rotation require a stopped-instance local edit and restart.
See [pilot setup](../../../orchestration-pilot.md) for configuration and rotation.


`POST /api/orchestration/works` accepts a versioned, retained create command only
after exclusive activation. Owner-scoped `GET /api/orchestration/works/:workId`,
`/events?after=&limit=` and `/commands/:commandId` expose the durable Work,
ordered history and receipt without an inference provider. New admission is 202;
canonical replay is 200 with the original receipt; changed command content is 409.
Work IDs use the `work_` namespace and are rejected by generic run/abort routes.
The Work stores its immutable policy/budget/base commit and absolute deadline;
no executor or legacy run is launched by these endpoints. See the pilot setup
reference above for the envelope and CLI commands.

Pilot connection inspection uses signed `GET /api/orchestration/connections`
with optional `workId` and `task` query parameters. Classified probes use
`POST /api/orchestration/connections/:id/probes`; only explicitly configured
external fake fixtures are executable in P0. A strict command envelope binds the
context fingerprint, task/class, target, expected version and durable command ID.
`POST /api/orchestration/works/:workId/commands` currently accepts only `resume`
with a typed payload. It revalidates fresh task evidence and queues eligible Work,
without resetting its budget/deadline or clearing unknown effects. A command
receipt acknowledges admission; poll Work/connections for observed results.
