# Command contract appendix

Parent: [Headless command interface spec](spec.md).

Status: ready-for-agent for the staged contracts below. All entries are proposed
version-1 interfaces. Registration requires the implementation milestone and its
acceptance gate; a documented reserved command is not an executable capability.

## Shared rules

- Canonical identity is dotted; CLI separates segments with spaces. All adapters use
  the common request/result envelope, errors, receipts, and resource enforcement.
- Inputs are closed objects: reject unknown fields, ambiguous argument sources,
  invalid enum values, negative limits, and requests exceeding task bounds.
- `workspaceId` refers to a runtime-registered workspace within the task grant. File
  `path` is relative to that workspace; absolute paths require explicit normalization
  into a granted workspace before admission. An ID or path is never proof of access.
- `expectedDigest` is the SHA-256 of existing file bytes; `createOnly` requires that
  the path does not exist. Every file write uses exactly one of these conditions.
- Results include provenance, per-operation failures, truncation, and artifact
  handles independently of caller-selected projections. A projection cannot hide
  mandatory status/error fields.
- Result `data` above the inline bound (32 KiB by default) is replaced by
  `{truncated, originalBytes, artifact, reason}`: `artifact` is the task artifact
  holding the full JSON, or null with `reason` `no_task` or the storage error code.
  The envelope's `truncated` is set and `artifacts` lists the reference.
- Cursor pagination is stable within a bounded snapshot. A changed/expired snapshot
  returns a typed error instead of silently skipping or repeating records.
- Every mutating/launch request uses a stable `requestId`. Observation calls can use
  fresh request IDs. Replaying a launch returns its execution handle and receipt;
  use `execution.get` for the latest lifecycle snapshot.
- Generate and journal request IDs before sending. After a lost response, use the
  receipt lookup or resend the same ID and payload; do not generate a replacement ID
  for an uncertain operation. Initial task admission has a caller/request receipt too.
- Secret values never appear in help, candidate descriptions, command arguments,
  traces, or persisted outputs. Secret references resolve only in the authorized
  runtime operation and follow output redaction policy.

## 1. Discovery: `catalog`

| Command | Input | Output and required behavior |
| --- | --- | --- |
| `catalog.list` | Optional `scope`, `cursor`, `limit`; optional `availableOnly` default true. | Scope summaries or command summaries with ID/version, purpose, effects, availability, and catalog hash. Resource visibility is checked for the caller; unpublished candidates are not shared. |
| `catalog.describe` | Exactly one of `commandId` or `scope`; optional exact `contractVersion`. | Complete semantic contract/schema or scope index with neighboring-scope examples. Missing versions return `unsupported_contract_version`; reserved capabilities are marked unavailable if explicitly requested and visible. |

Capability: `catalog.read`. Reading a contract does not grant its declared capability.
Documentation validation requires a purpose, a fitting example, a non-fitting example,
input/output schemas, effects, scope, preconditions, recovery, and completion signals.

## 2. Project file operations: `files`

| Command | Input | Output and required behavior |
| --- | --- | --- |
| `files.find` | `workspaceId`, optional glob `pattern`, `cursor`, `limit`. | Relative file paths, types, and bounded metadata; traversal cannot follow escaping links. |
| `files.search` | `workspaceId`, literal `query`, optional file glob and `cursor`/`limit`. | Bounded matches with relative path, line/range, excerpt, and content digest. Version 1 uses literal matching; regex is not an implicit input interpretation. |
| `files.read` | `workspaceId`, `path`, optional `offsetBytes`, `maxBytes`, `expectedDigest`. | Bytes encoded with explicit encoding, digest, range, size, truncation, and artifact reference when needed. Reject an expected-digest mismatch. |
| `files.write` | `workspaceId`, `path`, content or `contentArtifactId`, exactly one of `expectedDigest` or `createOnly`. | Atomic single-file replacement or creation, old/new digest, bytes written. Verify artifact visibility. Reject missing/non-granted parent directories or stale content. |
| `files.patch` | `workspaceId`, `path`, `expectedDigest`, ordered exact-text replacements with `oldText`, `newText`, and explicit `replaceAll`. | Validate all replacements against the buffered expected file before one atomic write. Empty/ambiguous matches fail; return old/new digest and applied counts. |

Capabilities: `files.read` for observations and `files.write` for mutations. Commands
resolve against granted roots, exclusions, current grant version, and file identity.
Errors include `path_denied`, `not_found`, `content_conflict`, `ambiguous_match`,
`invalid_encoding`, and `output_limit`. Version 1 does not implicitly delete files,
change executable mode, or create arbitrary parent directory trees.

## 3. Workspace preparation and integration: `workspace`

| Command | Input | Output and required behavior |
| --- | --- | --- |
| `workspace.status` | `workspaceId`. | Repository state where applicable, bounded changed-file manifest, dirty-state indication, and snapshot identity. Credentials and unrelated Git configuration are excluded. |
| `workspace.diff` | `workspaceId`, optional `baseSnapshotId` and selected relative paths. | Diff artifact and summary with base/current digests. Binary changes have explicit metadata. |
| `workspace.isolate` | `workspaceId`, optional selected paths. | New workspace ID and immutable base snapshot manifest. Capture supported selected uncommitted files without resetting the source; return `unsupported_snapshot` if it cannot preserve them. |
| `workspace.integrate` | Isolated `workspaceId`, `targetWorkspaceId`, `baseSnapshotId`, immutable `diffArtifactId`. | Validate both resources, artifact provenance, all target preconditions, and path modes before mutation. Apply only the recorded diff; return applied/conflicting paths, new digests, and journal artifact. No commit/push/reset/clean. |

Capabilities: `workspace.read`, `workspace.isolate`, and `workspace.integrate`, plus
the corresponding file read/write grants. Runtime-owned isolation directories are
explicit grant resources; they do not make their parent directory writable. Prevent
isolated Git metadata and hooks from widening filesystem or execution authority.

Integration is not an atomic transaction over multiple files. Preflight all targets;
revalidate at each apply. Interruption or a late conflict preserves an explicit
applied prefix and stops further writes. Never overwrite a conflicting user edit.

## 4. Launching operations: `exec`

| Command | Input | Output and required behavior |
| --- | --- | --- |
| `exec.process` | `workspaceId`, argv array, optional relative `cwd`, allowed environment overrides, `timeoutMs`, `mode` (`oneshot` or `session`), optional secret references allowed by the grant. | Admitted execution ID, process session ID in session mode, effective limits, receipt. Supervisor launches the exact argv under the validated backend. Missing binaries and launch failures are explicit outcomes. |
| `exec.script` | Exactly one of `source` or `sourceArtifactId`, JSON `input`, optional lower execution limits. | Immutable source/input artifacts, execution ID, effective limits, and receipt. Fresh ECMAScript state; only the specified host API is available. |
| `exec.task` | Objective, immutable completion checks/criteria, candidate definitions, requested limits, and mode (`reasoning`, `observe`, `auto`). Operator initial admission also supplies authenticated project/conversation selection. | Task execution ID with versioned candidates/checks, effective authority/limits, and admission receipt. `auto` requires a validated JEV policy; mode selection never creates extra authority. |

Capabilities: `exec.process`, `exec.script`, `exec.task`; process/file/network effects
also require resource grants. The caller's trusted run context supplies project/task
attribution. An authenticated run may create its initial task; child calls inherit it.

Operator CLI initial `exec.task` uses the authenticated task-admission route; the
server validates project/conversation ownership and creates the queued run/task.
With `--task-id`, it joins that task after ownership checks. Structured first use
derives the existing run from broker context. Neither path trusts a model-supplied
role or grant. Task tokens cannot create an operator run. Re-activating a task cannot
replace its active controller or reset its budget.

Each completion check pins its criterion, command/arguments digest, expected outcome,
and evaluator kind in a protected artifact. A test result is evidence only when it
matches that check and the workspace snapshot being verified.

Process launch always returns a handle; callers use bounded wait rather than an
unbounded synchronous call. Version 1 sessions support piped stdin/stdout/stderr.
PTY-dependent applications return a documented unsupported-mode result; PTY support
requires a later verified supervisor mode. Session input is bounded bytes with an
explicit encoding, never evaluated by the command adapter.

Shell execution is an explicit argv choice, for example a shell binary with its
command argument. Permission is enforced by actual resource confinement. Classifying
the shell text as harmless does not bypass that enforcement.

Task-specific candidate fields: unique ID, version, command ID/version and validated
arguments or script artifact/input, purpose, expected effects, preconditions,
referenced resources, completion signals, and provenance. Store immutable hashes.
Changes are admitted through a versioned candidate replacement, not mutation of a
candidate already used by a decision. These candidates are not globally discoverable.

## 5. Lifecycle and sessions: `execution`

| Command | Input | Output and required behavior |
| --- | --- | --- |
| `execution.get` | `executionId`, optional output cursor/limit. | Current state/version, type, parent/task links, completed/failed/unknown child summaries, output cursor, artifact references, remaining limits. |
| `execution.wait` | `executionId`, optional event cursor, `timeoutMs` within 30 seconds. | New events or current snapshot at timeout; does not change execution deadline or terminal state. Bounded long-poll replaces busy polling. |
| `execution.input` | `executionId`, `sessionId`, encoded bytes, optional `closeInput`. | Input receipt and sequence number, or typed closed/expired-session error. No input can cross task/session ownership. |
| `execution.cancel` | `executionId`, optional reason. | Cancellation request receipt and observed state. Final cancellation requires supervisor cleanup or an explicit cleanup-failure/unknown outcome. |
| `execution.resume` | Task `executionId`, `expectedVersion`, new candidate definitions and optional bounded evidence references. | Versioned resumed task admission using the same consumed budget and grant. Accept only `awaiting_agent`; do not resume terminal/unknown effects as if unexecuted. |
| `execution.verify` | Task `executionId`, `expectedVersion`. | Enter `verifying`, freeze ordinary admissions, settle active processes, and run pinned checks against an immutable snapshot. Record evidence; transition to `succeeded` only if all checks pass and the target snapshot is unchanged, otherwise `awaiting_agent` or an exhausted-limit terminal state. No supplied verdict is accepted. |
| `execution.reconcile` | Unknown `executionId`, `expectedVersion`, evidence references, and disposition. | Operator/supervisor-only append-only reconciliation. Confirmed success/failure or abandoned outcome never relaunches work; retain uncertainty/cost evidence and release process slots only after confirmed termination. |

Capabilities: `execution.read`, `execution.input`, `execution.cancel`,
`execution.resume`, and `execution.verify` restricted to owned or explicitly delegated
executions. `execution.reconcile` requires the authenticated operator or trusted
supervisor, not an ordinary task grant. Parent
task cancellation reaches all owned descendants. Read access does not imply input,
cancel, resume, or permission to read another execution's artifacts.

Natural-language criteria require an independent Verifier; if unavailable, verification
returns `awaiting_agent` with `verification_unavailable`. Earlier failed attempts remain
in the result history even after success. Reconciled process success does not complete
its parent task; the task still follows the verification contract.

## 6. Evidence: `artifact`

| Command | Input | Output and required behavior |
| --- | --- | --- |
| `artifact.put` | Bounded content, explicit encoding/MIME type, optional display name. | Opaque ID, digest, size, task/project ownership, retention. Cannot select a server path or overwrite an existing artifact. |
| `artifact.get` | `artifactId`, optional byte range within response limits. | Authorized content range and metadata; return `expired` or `not_found` without revealing another owner's storage details. |
| `artifact.list` | Optional producing execution ID and cursor/limit. | Artifacts visible to this task/principal with provenance and truncation metadata. |

Capabilities: `artifact.read` and `artifact.write`. Stored data may be redacted but
must never be silently altered after its digest is committed. Content deduplication
must not merge authorization between tasks. Unknown/recovery/Issue references pin
artifacts against ordinary retention cleanup.

## 7. Permission decisions and diagnostics

| Command | Input | Output and required behavior |
| --- | --- | --- |
| `approval.request` | Pending invocation ID or explicit requested resource/capability delta with reason. | Durable approval ID and exact displayed effect/scope, expiry, and version. Runtime normalizes the request; the agent cannot declare it approved. Admission may create this request automatically. |
| `approval.get` | `approvalId`. | Caller-visible pending/resolved/expired state, version, and outcome. No other task's arguments are exposed. |
| `approval.resolve` | `approvalId`, `expectedVersion`, approve/deny/revoke decision. | Operator-only resolution receipt; revalidate payload/resource/grant versions before releasing work. Revoke withdraws a released operation or an applied delta and stops the executions it authorized. |
| `system.health` | No arguments. | Bounded runtime liveness and command-backend availability, with no credentials or unrelated task content. |
| `system.status` | No arguments. | Redacted active mode, catalog/backend versions, and caller-visible task status. Administration fields remain operator-only. |

Operator admission may narrow the grant with `grant.capabilities` and list
`grant.approvalRequired`; each non-observation use of such a capability then waits
as one durable approval that holds no admission slot until released.
Task capability `approval.request` grants requests, not resolutions. Reuse the desktop
Decisions panel and existing gate API with persistence as the source of truth.
`system.configure` and `system.stop` remain reserved administrative contracts until
the corresponding lifecycle implementation is ready; they are never JEV task candidates.

## 8. Plan and Playbook contracts after prerequisites

| Scope | Commands and input commitments | Required domain behavior |
| --- | --- | --- |
| `project` | `list`, `get`; `update` accepts expected project version and metadata patch; `bind-playbook` identifies an exact published version. | Authenticate project access. Folder changes require a separate grant decision. Binding/version changes do not mutate existing Plans. |
| `plan` | `list`, `get`; `create` supplies graph or exact Playbook version and validated input slots; `patch` supplies Plan ID, expected version, and add/update/remove pending-node or edge operations. | Persist immutable complete revisions compiled from the patch. Check PM role, source conversation, Stage/Gate constraints, objective/criteria changes, and protected started nodes. |
| `plan` | `nodes` takes `planId`; `node-attempts` takes `planId`, `nodeId`, optional `limit` (default 20, maximum 100); `events` takes `planId`, optional non-negative `cursor` (default 0) and `limit` (default 50, maximum 100). | Reuse existing `nodes`/`node_attempts`/`events` domain reads with explicit task/project visibility. Preserve revision IDs and current-revision node summaries, newest-first attempt history, and oldest-first events strictly after the supplied cursor; an empty page retains the cursor. Bound large outputs with artifact references. |
| `plan` | `start`, `pause`, `resume`, `cancel`, `retry` supply Plan ID and expected version. | Call the existing domain transition and scheduler. Reuse its receipt identity and budget ledger; do not launch through `exec` to bypass admission. |
| `playbook` | `list`, `get`; `draft` creates a draft from content or a published version; `patch` has draft ID, expected draft version, and constraint edits; `diff` names the draft/base versions. | Validate Stage order, Gates, criteria and input slots. Agent-authored descriptions do not substitute for server constraint checks. |
| `playbook` | `publish` supplies draft ID, expected draft version, and reviewed diff identity. | Authenticated operator decision publishes one immutable version. Requests after intervening draft edits must not publish unreviewed content. |

Do not expose these mutations until the required PM/Playbook implementation exists.
`plan.get` may wrap existing reads earlier, but it is not the first workload and must
not imply that the other command contracts are already implemented.
Legacy `node_attempts` maps to canonical `plan.node-attempts` (`rushdino plan
node-attempts`); keep the old tool spelling during caller migration. Operator-wide
desktop visibility is not inherited by task principals; every read resolves the
task's project/conversation/resource grant before invoking the domain handler.

## 9. Scope expansion rules

`agent`, `conversation`, `memory`, `web`, `browser`, `media`, `cron`, and `skill` retain
the boundaries defined in ADR 0006. Each added command must have executable schema,
effects, ownership/resource selectors, examples, error/recovery contract, version,
and external E2E scenario before registration. Delegate/schedule grants have explicit
lifetimes; they cannot prolong or broaden a creating task's authority implicitly.

Scope discovery can list a reserved scope as unavailable for planning purposes.
JEV selection receives executable candidates only. A scope with no suitable command
must allow returning to another authorized scope or to the reasoning agent.
