# PM-managed fixed and adaptive script Workflows

Status: accepted. Extends ADR 0028 for schemaVersion 4 execution. Amended by
[ADR 0036](0036-retire-graph-schema-v2-v3.md): legacy graphs are retired and no
longer keep their contracts. Amended by
[ADR 0033](0033-remove-resource-budgets.md): cumulative planning reservations no
longer exist; batch count, graph size, node duration and retry limits still bound
adaptive execution.

A Workflow is a process of scripts, with either a fixed approved graph or
adaptive batches discovered from results. PM can author catalog drafts through
the Task tool; an operator approves a particular immutable version. Enabling a
version does not approve it. A running Task retains its admitted process snapshot.
Selection is auto, pinned to a preferred process, or adaptive exploration.

Ad-hoc exploration has a PM-authored, Task-local validator policy captured with
the initial plan; it is not a user-approved catalog version. Subsequent batches
cannot replace that policy. Validators are executable quality checks: the
runtime enforces their reports, schemas and quoted evidence, but cannot prove
that arbitrary JavaScript checks the business meaning of a criterion. Use a
reviewed catalog policy when that independent review is required.

Schema 4 nodes run JavaScript through the confined command Supervisor. Scripts
can transform data, invoke scoped process commands or open a supported local
coding-agent session. Typed graph edges carry data within a batch. Trusted
workflow context and durable outputs retain the original Task and Project.
Pure code and validators do not require a model provider. The qualified process
backend must be enabled and available; execution has no unconstrained fallback.

Each ordinary node requires its own validator. Candidate JSON, its digest and
the canonical criterion/evidence report are persisted together. The graph store
independently validates this evidence before exposing the output to dependents.
The synthetic final node runs the admitted whole-workflow validator. It must
satisfy the union of process and Task criteria with exact source quotes.

Fixed graphs retain their approved scripts and dependencies. A settled failure
requires review and explicit execution recovery; PM cannot replace a fixed graph
with an improvised repair inside the same run. Adaptive scripts may return one
continuation graph. Its batch is validated, persisted immutably and run in the
same phase. The final validator source remains the admitted policy; validated
outputs from older batches are available under batch-qualified node names.
Partial batches may fail final validation until the deliverable is complete.
Without a continuation, PM can plan another bounded batch from the evidence.

Each attempt/stage owns a distinct internal command Task and stable request
identity. Source and input cannot change after admission. Required children are
joined before success. Cancellation, timeout and restart preserve unknown effects
for reconciliation rather than replay. Batch count, graph size, node duration,
retry limits and cumulative planning reservations bound adaptive execution.
