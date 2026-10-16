# Workflows are dynamic graphs; Playbooks constrain them instead of fixing them

Status: Task/Workflow/Playbook terminology superseded by [ADR 0028](0028-task-process-phases.md). Execution recovery and immutable revision principles remain applicable.

There is one execution engine: a **Workflow** is a dependency graph built and revised by the PM as it learns more (immutable revisions, as today). A **Playbook** is not a fixed DAG; it is an ordered set of required **Stages**, QC **Gates** between them, acceptance criteria, and input slots. Inside each Stage the PM plans freely; the server rejects any revision that violates the Playbook's stages or gates. A fully rigid process is the degenerate case of one fixed node per Stage.

We chose this because fixed DAGs made the agent follow a mould rather than plan, while unconstrained workflows skip steps that matter (review, test, approval). Constraints enforced in code keep both properties with a single scheduler.

## Considered Options

- **Two separate kinds (dynamic Workflow + fixed template DAG)**: rejected; two engines, and fixed DAGs felt rigid.
- **Graph-level fixed template with locked runs**: superseded by Stage/Gate constraints.

## Consequences

- Agents revise Workflows through patch operations (add/update/remove pending node, add edge) that the server compiles into a new full revision, rather than resubmitting the whole graph.
- The PM may add or change pending nodes freely; changing objective or criteria, or removing started nodes, needs user approval.
- Concurrent edits use `expectedVersion`: the later writer is rejected; the UI rebases user edits onto the latest revision, and agents receive a "graph changed" event to re-plan.
- Playbooks live in a global library and are versioned. Projects bind a version and are offered upgrades; a new version never changes the version used by a running Workflow.
- Every Playbook change (user-requested or agent-proposed) is shown as a diff and takes effect only on Publish.
- Playbooks can carry cron triggers; runs report into the project conversation.
