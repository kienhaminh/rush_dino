# Orchestration pilot setup

RushDino can inspect trusted pilot profiles without an inference provider. This
release supports setup inspection, exclusive-instance activation, and durable Work
admission/history. It does not probe credentials or launch a pilot executor. Exclusive activation
fences legacy execution before reporting the instance enabled.

## Configure a dedicated instance

Stop the instance before editing its local `config.toml` and `credentials.toml`.
Set `security.hmac_auth_enabled = true` and
`security.dashboard_auth_enabled = false`. Store `api_secret` in the existing
credentials file, never in a profile. Every API request except `/healthz` then
requires the existing HMAC signature. Dashboard session cookies do not grant
operator access. Keep credentials readable only by their owner.

Add this section to the config, replacing the canonical repository root and the
existing provider profile ID. An API profile may be registered without a working
key; this stage validates its reference and does not assert connection readiness.
Use an absolute canonical root (`pwd -P`), with no symlink escape in relative
paths. A Git worktree is accepted, but is not an execution sandbox.

```toml
[orchestration.pilot]
version = 1
enabled = false
exclusive = false
test_mode = false

[[orchestration.pilot.workspaces]]
id = "project"
root = "/absolute/canonical/repository"
allowed_base_refs = ["dev"]
editable_paths = ["src", "tests"]
required_toolchains = ["cargo"]
required_inputs = ["Cargo.lock"]
scope_id = "local"
budget_id = "small"
connection_profile_ids = ["api-agent"]

[[orchestration.pilot.workspaces.tests]]
id = "unit"
argv = ["cargo", "test", "--locked", "--offline"]
cwd = "."
allowed_env_names = ["PATH"]

[[orchestration.pilot.scopes]]
id = "local"
allowed_operations = ["read", "edit", "test"]
allowed_tools = ["shell"]
network_policy = { mode = "denied" }

[[orchestration.pilot.budgets]]
id = "small"
max_attempts = 3
max_tokens = 20000
max_wall_time_seconds = 600
max_planning_attempts = 2
max_active_processes = 1
max_plan_nodes = 16
max_output_bytes = 1000000
max_artifact_bytes = 10000000

[[orchestration.pilot.connection_profiles]]
kind = "api"
id = "api-agent"
provider_profile_id = "existing-provider-profile-id"
```

Network allowlists accept hostnames or IP addresses, never URLs or credentials.
All bounds must be positive and finite. An optional `max_cost_usd` is also positive
and finite; no cost-enforcement capability is claimed during setup inspection.
Test `argv` is an exact argument vector, with a relative contained working
directory and an environment-name allowlist. It is not executed during validation.

Native CLI profiles use `kind = "native_cli"`, a stable `id` and `installation_id`,
an existing canonical `executable`, an explicit canonical `home`,
`config_dir` (required for isolated auth), `auth_mode` (`inherited` or `isolated`), and a `version_policy` such as
`{ mode = "exact", version = "1.2.3" }`. No login cache is read or copied and no CLI
is invoked here. Filesystem metadata validation is not a protocol, auth, scope or
inference probe. Actual version and capability qualification remains pending.

Fixtures may use `{ kind = "fake", id = "fake" }` only with `test_mode = true`.
The API marks them as fake; they are not production connections.

## Inspect and correct setup

After restart:

```sh
rushdino orchestration profiles
rushdino orchestration status
```

The CLI loads the existing operator credential and signs each request with a fresh
nonce. It does not print the credential. The corresponding GET endpoints are
`/api/orchestration/profiles` and `/api/orchestration/status`.

With both activation flags false, a successful response reports
`status: setup_only`, `execution_enabled: false`,
`connection_readiness: not_probed`, and `validation: startup_snapshot`. Profile
inspection returns workspace/test IDs, scope/budget choices and connection kinds;
it omits repository/executable/HOME paths and command arguments. Validation errors
return HTTP 422 with stable error codes and field names, without echoing inputs.
Missing or invalid HMAC authentication returns HTTP 401. There is no production
request field or header for injecting an operator identity.

Profile changes require a trusted local edit and restart. HTTP changes to the pilot
section return `pilot_restart_required`; unauthenticated attempts are rejected.
While pilot control is configured, HTTP attempts to disable HMAC, enable dashboard
auth, change storage location, or rotate/clear `api_secret` are rejected with HTTP
409. Other credential/provider settings retain their existing behavior behind
global HMAC. A `***` credential placeholder still means unchanged.

## Rotate the operator credential

Stop the instance, replace `api_secret` through trusted local setup, then restart.
The old signature is rejected and the new signature is accepted. The operator ID
is persisted separately in the instance database and survives secret rotation.
The CLI and server both preserve the existing secret decoding rule: hexadecimal
strings are decoded as bytes; other strings are used as their UTF-8 bytes.

This is a single local operator contract. It does not protect against a malicious
process running as the same OS user with access to the credential or database.
Future execution must revalidate profiles, paths, provider readiness and authority
at admission and dispatch; a setup snapshot does not authorize execution.

## Activate an exclusive pilot instance

Use a dedicated RushDino home. Stop/drain the old server and any legacy child
processes first; then set both `enabled = true` and `exclusive = true` locally
and restart. A mismatched pair is a typed setup error. Inspect status with the
same signed CLI commands. Activation does not require an inference provider.

The server takes OS-held locks on the canonical home and database before any
legacy recovery/worker startup. Normal servers hold shared locks; an exclusive
pilot excludes both another pilot and a normal server using the same home or
database. This protocol applies to current binaries only. Do not run an older
binary against an active pilot's storage. Lock files are permanent coordination
inodes: their contents/PIDs/age have no authority, and they must not be deleted.
The OS releases ownership when the process exits.

Activation then inspects durable legacy runs, workflow steps, cron receipts,
kanban assignments and inbox processing state without changing their status.
Pending/running/unknown activity blocks activation. A cron row marked `ok` but
without `completed_at` is still running. Restart-synthesized failures and recorded
timeouts remain unresolved. Residual ACP session records also block activation:
a completed ACP prompt does not prove its native process exited. The current
server has no registered ACP execution routes; this does not enable them.

On success, status reports `exclusive_ready`, `execution_enabled: true`,
`dispatcher_owned: true`, and `legacy_execution_blocked: true`.
`work_dispatch_available: false` explicitly means coding Work cannot run yet.
Invalid profiles return typed setup errors. Lock contention or unresolved legacy
activity leaves a signed inspection server in `activation_blocked` with
`execution_enabled: false` and reason `pilot_dispatcher_owned` or
`pilot_legacy_unresolved`. All legacy fences stay closed in this state. Stop the
inspection server before draining/reconciling through the legacy instance, then
restart; this release never clears unresolved evidence automatically.

The immutable startup policy survives provider reloads. Workflow/cron execution,
team assignment/handoff, direct scripts, shell broker calls and all legacy agent
tools (including later MCP registrations) return `unsupported_in_pilot` before
effects. Source/config/provider mutations, manual KG backfill, upgrade and restart
APIs are also unavailable in this mode; edit trusted setup while stopped. Legacy
cron, kanban/inbox, external gateway adapters, MCP discovery, KG backfill and asset
sync do not start. Ordinary HTTP inference, webchat transport and status reads can
remain available; legacy tools in those chats stay blocked.

This is an activation boundary, not a general process sandbox or proof about
untracked processes from old binaries. Use fresh dedicated storage when legacy
process ownership cannot be established. Normal setup-only/non-pilot execution
behavior is preserved apart from participating in the shared ownership lock.

## Submit and reopen Work

Once the instance reports `exclusive_ready`, submit a request without an inference
provider. The CLI saves the complete command envelope before sending it:

```sh
rushdino orchestration work submit \
  --request 'Fix the failing parser test' \
  --objective 'Parser handles empty input' \
  --criteria 'Add a regression test' \
  --workspace-profile-id project --base-ref dev \
  --scope-profile-id local --budget-profile-id small \
  --envelope ./parser-work.json
rushdino orchestration work retry --envelope ./parser-work.json
rushdino orchestration work status work_<uuid>
rushdino orchestration work events work_<uuid> --after 0 --limit 100
rushdino orchestration work receipt work_<uuid> <command-uuid>
```

Keep the envelope after a timeout or lost response. `retry` preserves its bytes,
Work ID and command ID while generating a new HMAC transport nonce. It does not
create a replacement Work. The envelope is created exclusively with owner-only
permissions; an existing file is never overwritten. It contains the request and
profile IDs, not credentials, but may contain sensitive requirement text.

The new signed HTTP endpoints are:

| Method and path | Result |
| --- | --- |
| `POST /api/orchestration/works` | Admit one Work, receipt and event atomically |
| `GET /api/orchestration/works/:workId` | Current Work, immutable policy/base/deadline and budget summary |
| `GET /api/orchestration/works/:workId/events?after=0&limit=100` | Ordered events and `nextCursor`; limits are 1–200 |
| `GET /api/orchestration/works/:workId/commands/:commandId` | Original durable admission response |

The create body uses `schemaVersion: 1`, a UUID `commandId`, a client-generated
`work_<uuid>` ID, `expectedWorkVersion: 0`, `expectedRevisionId: null`, `request`,
`workspaceProfileId`, `baseRef`, `scopeProfileId` and `budgetProfileId`. Optional
`objective`, `criteria` and `conversationId` materialize as null, an empty list and
null. IDs use canonical lowercase hyphenated UUIDs. Unknown/duplicate JSON fields,
non-finite numbers and oversized envelopes are rejected. Object key order does not
change command identity; criterion order does. The envelope is limited to 64 KiB.
The server takes identity from verified HMAC context; an `actor` field grants no
access and is rejected.

New admission returns HTTP 202 with `receipt`, `workId`, nullable `runId` and
`revisionId`, `workVersion`, `eventCursor` and `replayed: false`. Exact retry returns
HTTP 200 with the same receipt/IDs and `replayed: true`. Reusing a command ID with
different content or original version fields returns 409. Current authentication
is checked before any receipt is exposed; foreign Work IDs are hidden as 404.
Database failure returns 503, never a successful receipt. Generic run read/wait/
abort endpoints reject pilot Work IDs with `pilot_id_requires_orchestration`.

Admission freezes the selected workspace, scope, connection references, budget
and resolved local Git base commit. The absolute deadline includes time waiting
for input, connections and server downtime. Configuration changes and retries do
not replace the admitted snapshot or restart that deadline. Missing requirements
remain `waiting_for_input`; otherwise new Work remains `waiting_for_connection`
with `connection_not_probed`. A durable receipt means accepted, not completed.
The owning server records an expired waiting Work as failed when its snapshot is
read, provided no reservation has an unresolved execution effect. A secondary
inspection server cannot make that transition. Reservations also reject expired
deadlines; there is no executor or background deadline dispatcher in this slice.
Deleting a legacy conversation or workflow template cannot cascade into Work
history. No Run, executor, inference call or coding process is created here.

All budget fields shown above are required positive limits. Existing pilot configs
must add the new planning/process/plan/output/artifact limits before activation.
Planning attempts cannot exceed total attempts; wall time is at most one year,
integer resource limits fit SQLite's signed 64-bit range, and an optional cost cap
is at most USD 1 billion. These are admission bounds, not a claim that an external
adapter already enforces a hard cost or descendant-process cap.

The shared ledger reserves resources transactionally from the admitted budget.
Attempt counters remain charged across failures; concurrent reservations cannot
spend the same capacity. Unknown effects keep their process/token/cost reservations
until trusted reconciliation provides evidence. A timeout alone cannot refund
usage. The public budget summary distinguishes known usage, unknown usage and
outstanding reservations. Reservation and settlement are internal authority APIs;
there is no HTTP endpoint that lets a client assert a process ended or claim a
refund. Fixture probes consume this ledger now; planning will reuse it in the next
slice.

## Inspect readiness and run bounded fixture probes

The P0 probe path supports only explicitly configured external fake executables.
Native CLI and API bindings remain unqualified: these endpoints never inspect their
credential caches, refresh a login, install tools or call a live provider. A fake
binding is a trusted harmless test fixture, not an OS sandbox for arbitrary code.

Add a `[orchestration.pilot.connection_profiles.probe]` table to a `kind = "fake"`
binding with `test_mode = true`. Its required fields are `executable`, `home`,
`config_dir`, `path` (an array of canonical directories), `account_id`,
`keychain_scope`, `version = "1"`, `allowed_classes`, `timeout_ms`,
`max_output_bytes`, `freshness_seconds` and `setup_budget_id`. Paths must exist.
Timeout is at most 30 seconds, combined stdout/stderr capture at most 64 KiB, and
evidence freshness at most one hour. Account/keychain identifiers are synthetic
context labels, never credentials. No arbitrary environment values are accepted.

A Work scope must separately permit the exact operations `probe_metadata`,
`probe_protocol`, `probe_auth`, `probe_inference`, `probe_tool`, and
`probe_lifecycle` that it needs. Each class also needs permission in the binding's
`allowed_classes`. Setup probes use that explicit binding permission and a durable
accounting-only Work backed by `setup_budget_id`; its identity, limits and deadline
survive restarts and configuration changes. After the first setup command, use the
returned Work ID/version for further probes. An expired setup budget is not reset
by retrying or editing configuration.

```sh
rushdino orchestration connections --work-id work_<uuid> --task planner
rushdino orchestration probe fixture --work-id work_<uuid> \
  --expected-work-version 1 --task planner --class metadata \
  --context-fingerprint <fingerprint-from-connections> --envelope ./probe.json
rushdino orchestration probe-retry fixture --envelope ./probe.json
rushdino orchestration work resume work_<uuid> --expected-work-version <current> \
  --connection-id fixture --envelope ./resume.json
rushdino orchestration work resume-retry work_<uuid> --envelope ./resume.json
```

`GET /api/orchestration/connections?workId=...&task=planner` reports all reasons,
ordered as missing, unsupported, auth_required, blocked, unknown, ready. Readiness
requires fresh observed metadata/protocol/auth/inference/tool/lifecycle evidence
for that exact task and reconstructed child context. Installation alone is never
ready. Tool evidence must include the requested role and scope; lifecycle evidence
must be explicit. The observed model can be null even when a model was requested.
All observations are synthetic fixture evidence, not live qualification.

`POST /api/orchestration/connections/:id/probes` takes a strict version-1 envelope
with `commandId`, optional `workId`, `expectedWorkVersion`, `expectedRevisionId`,
`contextFingerprint`, `task`, `class` and optional `requestedModel`. The only model
the fixture protocol can report is `fixture-model`. The first non-Work setup probe
uses expected version zero. Receipt replay preserves the original request and
IDs; a probe receipt acknowledges admission, not successful qualification. Poll
connections or Work status for the sanitized result. CLI retained envelopes bind
the endpoint target as well as the exact body, preventing retry against another
connection or Work.

The fixture executable receives fixed argv `--rushdino-probe-v1 <class>` and a
bounded JSON stdin containing task/requestedModel. Its environment is cleared and
rebuilt with only configured PATH, HOME, XDG_CONFIG_HOME and the two synthetic
fixture account/keychain labels. Binary bytes, configuration metadata and context
are fingerprinted; changed or expired evidence cannot be reused on resume. Raw
stdout/stderr and parser errors are discarded; only strict enum-based protocol
results and numeric accounting reach storage, events and CLI output.

Admission atomically writes the command receipt, shared budget reservation and
launch intent. Unix process ownership is retained in memory for bounded group
cleanup; stored PID/token values are diagnostics, not restart signaling authority.
Timeout or restart with an unresolved intent keeps the Work unknown and retains
its reservations. A new command ID cannot bypass that fence. This slice does not
implement cancellation/reconciliation of unknown effects; #44/#45 add that path.

`POST /api/orchestration/works/:workId/commands` currently supports only `resume`:
its envelope has the original expected version/revision and payload
`{ "preferredConnectionId": "fixture", "task": "planner" }`. Resume rechecks
policy, exact context and fresh evidence, then queues the waiting Work atomically.
It preserves the original budget/deadline and cannot clear unknown, terminal or
cancelled state. Setup accounting Works cannot be resumed. Out-of-policy binding
changes report `connection_decision_required`; the decision workflow belongs to
#48. No planner or coding executor is launched by resume in this slice.
