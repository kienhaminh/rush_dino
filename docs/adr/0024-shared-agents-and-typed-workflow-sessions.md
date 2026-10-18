# Shared agents, Project sessions and typed Workflow execution

Status: accepted; Workflow execution (version 3 graphs and `agent_session` nodes) superseded by [ADR 0036](0036-retire-graph-schema-v2-v3.md); Project PM ownership superseded by [ADR 0026](0026-main-selects-teammates-by-role.md); supersedes the agent-ownership parts of ADR 0010 and the node-capability proposal in ADR 0012.

## Decision

Agent definitions belong to the whole system. They define instructions, skills,
tools and model preferences; they are not copies made for each task or Project.
New installations include Rex as the shared Project manager alongside the five
specialists. A new Project assigns Rex and creates a separate PM session. Main
routes a Project request to its assigned PM, which evaluates the documents and
current state before challenging, clarifying or executing the request.

The PM reuses shared specialists through Project-scoped sessions. Session
identity, transcript, workspace, queue and authority are independent of the
agent definition. Project A must never inherit Project B's conversation or
permissions merely because both use Rex or Ankylo. A PM may inspect shared
definitions but cannot create or mutate the shared team. Main creates a lasting
definition only for an explicit user team-management request.

Existing Project-specific definitions and transcripts are retained during
migration, including customized instructions. Existing assignments continue to
reference them. They become reusable definitions; migration does not merge
agents based on similar names or prose. Deleting a Project never deletes a
shared agent definition.

## Workflow execution

One Workflow engine supports both ad-hoc task graphs and reusable templates.
Version 2 content-only agent graphs remain valid. Version 3 adds `function` and
`agent_session` nodes. Nodes declare input/output schemas and immutable static
arguments. Edges declare dependency and JSON Pointer mappings; `__input` is the
source for graph-level input. Explicit `dependsOn` must agree with incoming
node edges, retaining one scheduling interpretation across clients.

The JSON Schema contract is a bounded, documented subset, not arbitrary JSON
Schema. Unsupported keywords fail admission. Runtime validates actual mapped
input before launch and actual output before success; invalid JSON cannot
unlock a consumer. Mappings cannot overlap destinations or refer to undeclared
schema paths. Size and depth limits apply to definitions and values.

Functions are registered by the server, with fixed authority. The initial
registry supplies `json.identity`, `library.read` and `library.search`. Library
functions require a persisted Project binding and never launch shell commands,
write documents or call a model. They reserve zero model tokens. Future
effectful functions need an explicit idempotency and reconciliation contract.

An agent-session node uses a separate attempt transcript and the agent snapshot
bound at Workflow admission. It runs the normal bounded tool loop within Project
authority; it cannot administer the team, message other sessions, create nested
Workflows, or launch `coding_agent`/`command` subruns. Shell commands use process
group cleanup when cancelled on Unix. Prompt and allowed tool names are frozen
in the Workflow epoch; older epochs without a tool snapshot require a new run
for session execution. Completed steps are checkpointed. The dispatcher reserves
and settles aggregate model usage once; nested tool inference remains separately
metered against the same Workflow and Project. Cancellation, restart or timeout may leave external
effects: an interrupted session remains unknown until reconciliation, rather
than being silently replayed. A worktree or session is not itself an OS sandbox.
The per-call completion limit uses estimated prompt tokens; provider-reported
usage is checked after each call. This bounds continuation but cannot guarantee
an exact billing ceiling when the provider counts more prompt tokens than estimated.

Templates store immutable versions and a parameter schema. Saving a template
does not execute it. Each run binds one version and its input, creates its own
graph revision and uses the same scheduler, limits, events and recovery as an
ad-hoc graph. Editing a template cannot mutate an admitted run. A retry of the
same command must recover the same run, and changed content under that command
identity must be rejected.

## Consequences

- Team lists describe global capabilities; Project assignments describe use.
- PM requests serialize per Project session; different Projects can run together.
- Template revision, graph revision, Workflow run and node attempt are distinct
  identities. Each has its own optimistic concurrency or idempotency boundary.
- Model-assessed acceptance remains advisory about semantic quality; schema
  validation only proves data shape, not software correctness.
- Existing security, tool fencing and kill-switch contracts remain
  applicable to every session.
