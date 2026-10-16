# Tasks progress through reusable Workflow phases

Status: accepted. Schema 4 script processes extend this model in [ADR 0029](0029-script-workflow-runtime.md). Supersedes the Task/Workflow/Playbook terminology in ADR 0002.

A Task is the user's request and completion criteria. A Workflow describes the
process for one phase, while the agent plans the nodes for that particular Task.
Results select the next phase or support completion. Reusing fixed DAG templates
as Tasks would conflate the request, reusable guidance and execution history, so
we persist these separately and retain each phase's Workflow version.

The existing durable graph engine executes generated nodes and continues to own
attempts, effects, budgets, verification and recovery. Existing graph APIs and
records remain compatible execution audit surfaces; `/api/processes` names the
new reusable Workflow catalog without changing `/api/workflows` consumers.
The parent Task controller records routing decisions and child execution intent
before starting work, and never treats an unknown effect as a safe retry.
Automation triggers and schedules are outside this change.

Settled failed phases route back to the planner with their successful partial
outputs, failed attempts and verifier reports. A repair is a new phase with a
new execution graph; it never resets the old attempt budget or changes its
frozen graph. The original Task phase and token limits also bound repairs.
Only completed, verified phases can supply Task completion evidence.

Running or unknown attempts prevent further planning. After an interrupted
execution, the operator reconciles uncertain effects through its execution
audit, then resumes the Task to plan a separate repair. An interrupted or
rejected outcome-planner call also needs explicit Resume and a new planning
identity. Once an outcome call captures a phase, that child cannot be restarted
or retried; its evidence remains stable for subsequent planning.
