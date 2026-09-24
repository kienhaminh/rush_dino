# Orchestration pilot setup

RushDino can inspect trusted pilot profiles without an inference provider. This
release supports setup inspection and exclusive-instance activation. It does not
create Work, probe credentials, or launch a pilot executor. Exclusive activation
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
