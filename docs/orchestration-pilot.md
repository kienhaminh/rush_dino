# Orchestration pilot setup

RushDino can inspect trusted pilot profiles without an inference provider. This
release supports setup inspection only. It does not create Work, probe credentials,
launch an executor, or isolate legacy workflows. Execution and exclusive mode are
rejected at startup until the activation interlock is implemented.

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

A successful response reports `status: setup_only`, `execution_enabled: false`,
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
