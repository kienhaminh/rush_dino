# Retire Workflow graph schema versions 2 and 3

Status: accepted. Supersedes the Workflow execution parts of ADR 0012 and
ADR 0024. Amends ADR 0029: legacy graphs no longer keep their contracts.

Script graphs (schemaVersion 4, ADR 0029) are the only executable Workflow
graphs. Version 2 `agent` nodes, version 3 `function` and `agent_session`
nodes, the model-assessed `__verify` node, graph templates and the legacy Task
router are retired. Two engines with different evidence, recovery and authority
models made every Workflow change double, and the newer one already covers
Task processing, validation and recovery.

## Admission

Every admission path validates through the common graph contract, which now
refuses schemaVersion 2 and 3 with the diagnostic `graph_schema_retired`. This
covers Workflow create and revise (agent tool, HTTP API, desktop apps),
scheduled clones and Task planning. Templates only hold version 3 graphs, so
`template_save` and `template_run` are refused; saved templates stay readable. The agent tool
schema offers only the schemaVersion 4 shape.

Workflow processes must declare a `fixed` or `adaptive` mode. The built-in
guides without a mode ran only through the legacy router; they are no longer
seeded or selectable. A Task with automatic selection and no fixed process is
planned as an adaptive script batch. A Task whose phase was planned by the
legacy router, or pinned to a process without a mode, stops with a
needs-attention reason instead of being re-planned. Tasks need the confined
process backend; there is no model-only fallback.

## Stored data

Revisions, template versions, attempts and events are immutable and durable,
so they are not rewritten. Migration `retire_graph_v2_v3` closes what is still
open:

- Workflows in a non-terminal state whose current revision is version 2 or 3
  become `failed` with reason `graph_schema_retired`, with a `workflow_state`
  event so the originating conversation is told.
- Their `running` or `unknown` attempts become `failed`. An unknown
  `agent_session` attempt may have had effects; they are not reconciled.
- Enabled schedules whose source Workflow is version 2 or 3 are disabled with
  a `last_error` asking for a schemaVersion 4 source.

A Task phase or batch whose Workflow was closed this way is not migrated: the
Task dispatcher reads the failed Workflow, and a Task planned by the legacy
router stops with a needs-attention reason on its next pass.

The dispatcher fails a Workflow whose stored graph is version 2 or 3
(`graph_schema_retired`) or cannot be loaded (`graph_unreadable`) and keeps
dispatching the others.

## What is lost

- A node that calls a model without tools, and a node that runs a shared
  teammate (`agentId`) in a bounded tool loop. Scripts can open a coding-agent
  session (`coding_agent.run`) but not a RushDino teammate or a bare model call.
- The `json.identity`, `library.read` and `library.search` functions.
  `files.read` reads the Project workspace, not the managed Library.
- Graph templates. Fixed script processes are the reusable form.
- Per-node model profiles and Jev model routing for Workflow nodes.

These gaps are tracked in [tech-debt](../tech-debt.md). The executors, the
template store and the legacy router are removed in follow-up changes; until
then they are unreachable from admission.
