# Tasks, Workflows and environments

A Task is the user's request and its completion criteria, performed using one
Workflow. Workflows are processes of validated scripts, either fixed and
approved in advance or adaptive and discovered in batches from results;
schemaVersion 4 script graphs are the only executable form. A phase can own a runnable
Environment so the operator can try the result before accepting it. Execution
history is immutable, and an effect whose outcome is unknown is reconciled by
the operator, never silently replayed.

## Deleting Tasks and Workflows (ADR 0085)

- Task and reusable Workflow deletion hides the item while retaining its
  history and uses its current version to reject concurrent changes.
- A Task with unsettled work cannot be deleted. A Workflow definition still
  needed by an active Task, pending proposal or schedule cannot be deleted.
  Scheduled targets are checked again at the database boundary to prevent races.
- Workflow execution records remain part of Task history and are not deleted
  separately.

Why: operators need to remove finished or obsolete items without losing the
evidence needed to understand or recover work.

## Tasks and Workflow execution (ADR 0002, ADR 0028)

- A Task holds the request and completion criteria; its Workflow supplies the
  process and validator. A reusable Workflow version is approved before use;
  ad-hoc adaptive exploration instead captures a Task-local validator policy.
- Request, reusable guidance and execution history are persisted separately.
  Phase and batch records retain execution history; adaptive batches run within
  the same phase. A batch that passes the final validator completes the Task.
- There is one durable graph engine. It owns attempts, effects, verification and
  recovery. Graph revisions are immutable; a change produces a new full revision,
  and concurrent writers are resolved by optimistic concurrency.
- The Task controller records child execution intent before starting work and
  never treats an unknown effect as a safe retry. Running or unknown attempts
  block further planning; the operator reconciles uncertain effects before Resume.
- A fixed Workflow failure requires review and explicit recovery. Adaptive
  execution can plan another bounded batch from settled evidence without changing
  the admitted final validator. Recovery of older planner records can create a new
  phase record; it does not establish automatic progression through Workflows.

Why: reusing fixed DAG templates as Tasks conflated the request, reusable
guidance and execution history. ADR 0002's Playbook/Stage/Gate vocabulary is
superseded; its immutable-revision and recovery principles remain. ADR 0028's
multi-phase routing and repair model is superseded by ADR 0079 and the script
execution contract in ADR 0029 and ADR 0036.

Planned: reusable stage/gate constraints (formerly Playbooks: required stages
and QC gates enforced by the server, bounding what the planner may produce)
remain the intended direction. They are not built yet.

## One Workflow performs a Task (ADR 0079)

- A Task uses one fixed Workflow or a Task-local adaptive process (ADR 0084). Adaptive execution may discover
  and run bounded batches in the same phase under the admitted validator policy.
- Passing the final validator completes the Task. A failed fixed Workflow needs
  review and explicit recovery; an adaptive Workflow may plan another batch
  from settled evidence within its limits.
- Phase records remain part of execution history and legacy recovery can create
  a new phase record. They do not promise automatic routing to another Workflow
  or a new repair phase.

Why: Task completion is decided by its Workflow validator, and adaptive batches
already carry forward evidence without changing the Task objective. Retaining
phase records preserves recovery and history without presenting unsupported
multi-Workflow progression as current behavior.

## Saved Workflows are fixed plans (ADR 0084)

Workflow outcome notifications follow their originating private Telegram conversation under ADR 0090; they do not infer a destination from recent chat activity.

- A saved Workflow is a fixed, predefined plan: an approved graph of scripts a
  Task follows step by step. The web editor creates and edits fixed Workflows
  only; it has no mode, step limit or initial-script choice, and saves the step
  count as the graph limit.
- Adaptive work is a Task option ("Coordinator decides"), planned as a
  Task-local process and followed on the Task's page. It is not saved,
  approved or listed as a Workflow.
- A definition's details page draws its saved steps before any run; run history
  stays on the Task.
- The server refuses to save a Workflow in adaptive mode and never selects a
  saved adaptive definition, and an adaptive Task cannot name a Workflow.
  Saved adaptive definitions were removed from the local catalog. Task phase
  snapshots that captured one are immutable and still read, so a phase admitted
  under one keeps running.

Why: a reusable Workflow is something an operator plans and reviews in
advance; an adaptive process is discovered while a Task runs, so saving it gave
an empty plan with nothing to review.

## Scheduled Workflows run as Tasks (ADR 0076)

- A Task automation records the Project, request, completion criteria and selected Workflow. Each occurrence creates and starts its own Task; a non-reentrant schedule waits while that Task needs attention.
- Each occurrence keeps its admitted target and Task identity so recovery can replay creation and starting without duplicating work or picking up later schedule edits.
- An automation with an unfinished Task occurrence cannot be deleted until that occurrence is resolved; its receipt remains available for recovery.
- Legacy schedules that reference an execution graph cannot be converted without a Task specification. New triggers require reconfiguration; already admitted occurrences retain their recovery path and history.

Why: a Workflow is used to perform a Task, while a schedule must remain recoverable without guessing missing Task inputs or replaying uncertain work.

## A Task can start from an idea and is prepared before execution (ADR 0065)

- The operator may file a rough idea instead of a written request. The Task is
  created with no criteria and enters Preparation at once; execution does not
  start until the operator approves a Proposal.
- Preparation is a record beside the Task (`task_preparations`), not a Task
  state: the Task is `planning` while Rex, in the coordination role, works and
  `needs_attention` while a question or the Proposal waits for the operator, so
  the existing lanes, dispatch loop, cancel and recovery apply unchanged. Its own
  states are reading, asking, proposing, proposed, approved and cancelled.
- Rex reads the idea, the Library documents the operator named and the enabled
  Workflows, then either asks at most three questions, each with suggested
  options, or proposes directly. Questions are asked in one round; after the
  answers Rex must propose.
- Questions belong to the Task, are stored durably on its Preparation and are
  answered through the Task command `answer` with an answer or `skip` ("use your
  best guess"). They are not input requests: those live in memory and are bound
  to a live run, while a Preparation question must survive a restart.
- The Proposal holds a title, the request, the Done when criteria, an optional
  Workflow choice (or none, so the planner chooses) and what changed from the idea.
  The operator approves it with the Task command `approve`, optionally edited.
  Approval stores the final values beside Rex's proposal, writes them onto the
  Task, pins the Workflow if chosen and starts the Task exactly as `start` does.
- Answering and approving are operator decisions; an agent's Caller cannot make
  them. Preparation model calls are recorded in `task_preparation_calls`. Like
  phase planning, an interrupted or rejected call is never replayed: the Task
  needs attention and a Resume makes a new attempt.

Why: a written request with criteria is the hardest part of filing a Task, and
an agent that guesses the criteria silently commits the operator to work they
did not approve. A separate Task state would need a rebuild of the `tasks`
table and its four dependent tables for no behavior the existing states lack.

ADR 0065 originally proposed a Discussion mode without a Workflow; that unbuilt
proposal is superseded by the one-Workflow Task decision in ADR 0079.

## Workflows are fixed or adaptive script processes (ADR 0029)

- A process declares a `fixed` or `adaptive` mode. A fixed process has
  an approved graph of scripts and dependencies; an adaptive one discovers
  bounded batches from results. Only fixed processes are saved as Workflows;
  an adaptive one is Task-local (ADR 0084).
- Main may author reusable Workflow drafts; reusable ones are fixed (ADR 0084). An operator approves a specific immutable
  version; enabling a version does not approve it. A running Task keeps the
  process snapshot it was admitted with.
- Process selection is automatic, pinned to a preferred process, or adaptive
  exploration. Automatic selection with no fixed process plans an
  adaptive batch.
- Ad-hoc exploration uses a Task-local validator policy, authored by the Task
  planner (which acts in the PM role) and captured
  with the initial plan. It is not a user-approved reusable Workflow version, and later
  batches cannot replace it. Where independent review of the checks is required,
  use a reviewed reusable Workflow.
- Nodes run JavaScript through the confined command Supervisor. Scripts can
  transform data, invoke scoped process commands or hand a task to RushDino's
  own agent (`agent.run`, ADR 0056). Typed graph edges carry data only within a batch. Trusted workflow
  context and durable outputs retain the original Task and Project. Pure code
  and validators need no model provider.
- Tasks need the qualified confined process backend. There is no unconstrained
  or model-only fallback.
- Every ordinary node has its own validator. The candidate output, its digest
  and the criterion/evidence report are persisted together, and the graph store
  validates that evidence independently before dependents can see the output.
  A final whole-workflow validator must satisfy the union of process and Task
  criteria with exact source quotes.
- A fixed graph keeps its approved scripts. A settled failure needs review and
  explicit execution recovery; the planner cannot swap in an improvised repair within
  the same run.
- An adaptive script may return one continuation graph, which is validated,
  persisted immutably and run in the same phase. The admitted final validator
  stays authoritative; outputs of earlier batches stay available under
  batch-qualified names. Partial batches may fail final validation until the
  deliverable is complete. Without a continuation, the planner may plan another
  bounded batch from the evidence.
- Each attempt or stage has its own internal command Task and stable request
  identity. Source and input cannot change after admission, and required
  children are joined before success. Cancellation, timeout and restart keep
  unknown effects for reconciliation rather than replay.
- Adaptive execution is bounded by batch count, graph size, node duration and
  retry limits. There are no spend or token budgets (ADR 0033); all Workflows
  are also bounded by the kill switch, auto-pause after repeated failures,
  attempt and node limits, wall-time deadlines and output limits.

Why: validators make quality checks executable and enforced, though the runtime
cannot prove that arbitrary code checks the business meaning of a criterion. A
fixed graph is the reviewed, repeatable form; adaptive batches cover work whose
steps are not known in advance, while the admitted validator policy keeps the
objective fixed.

## Typed graph contracts and execution identities (ADR 0024)

- Nodes declare input and output schemas and immutable static arguments; edges declare dependencies and JSON
  Pointer mappings. Explicit dependencies must agree with incoming edges, so
  every client reads one scheduling interpretation.
- The schema language is a bounded, documented subset of JSON Schema.
  Unsupported keywords, overlapping destinations and undeclared paths fail
  admission, and size and depth limits apply to definitions and values.
- Mapped input is validated before launch and output before success; invalid
  JSON cannot unlock a consumer.
- Graph revision, Workflow run and node attempt are distinct identities, each
  with its own concurrency or idempotency boundary. A retry of the same command
  recovers the same run; changed content under that identity is rejected.
- Schema validation proves data shape, not correctness. A worktree or session is
  not an OS sandbox; existing security, tool fencing and kill-switch contracts
  apply to every execution.

Why: one explicit, bounded contract keeps clients consistent and stops malformed
data from propagating. ADR 0024's version 3 `function` and `agent_session` nodes
and graph templates are superseded by ADR 0036; its agent-ownership decisions are
recorded elsewhere.

## Script graphs are the only executable Workflow graphs (ADR 0036)

- Every admission path refuses graph schemaVersion 2 and 3. The legacy node
  kinds, the model-assessed verify node, graph templates and the legacy Task
  router are retired. Fixed script processes are the reusable form; saved
  templates stay readable but cannot be saved or run.
- Processes without a mode are no longer selectable. A Task planned by the legacy
  router, or pinned to a process without a mode, stops with a needs-attention
  reason instead of being re-planned.
- Neither the web nor the server offers a conversion path for a process
  without a mode; such a process should be removed
  from the catalog. The server still reads mode-less definitions because Task
  phase snapshots that captured them are immutable.
- Stored revisions, template versions, attempts and events are never rewritten.
  Open legacy Workflows were closed as failed, and their running or unknown
  attempts became failed; schedules on a
  legacy source were disabled. Effects of interrupted legacy agent sessions were
  not reconciled.
- The dispatcher fails a Workflow whose stored graph is retired or unreadable and
  keeps dispatching the others.
- Execution, deadlines and the kill switch remain responsive while a state check
  waits for database capacity. A failed state check still stops the attempt with
  an uncertain outcome; it never authorizes replay.
- Accepted losses: Workflow nodes no longer call a model directly or run a
  RushDino teammate, Library functions and per-node model routing are gone.
  Scripts can still hand a task to RushDino's agent with `agent.run`. Gaps are
  tracked in tech debt.

Why: two engines with different evidence, recovery and authority models doubled
every Workflow change, and the script engine already covers Task processing,
validation and recovery.

## Each Task phase can run its candidate in an Environment (ADR 0039)

Status: partly built. The worktree runtime, Workflow access, data strategies and
UI are built; containers, Supabase/Neon branches and tailnet publishing are
deferred.

- An Environment belongs to a Task phase and outlives the Workflow run that
  created it, so the operator can try the result afterwards.
- It has four layers, each enabled only when needed: source (a runtime-owned git
  worktree on its own branch from a recorded base commit), processes (long-running
  services launched by the Supervisor as a group, outside the per-command
  deadline, and stopped on release, TTL expiry, by the operator or via
  `rushdino env`), access (a server-allocated port and a stable local URL) and data (an
  explicit strategy: none or a SQLite copy; a prototype never reads or writes
  the real database).
- The shell fence's writable folders are widened per Environment, not to the
  whole Project folder.
- The repository declares its environment in a committed, versioned file; new
  needs add sections rather than change existing ones.
- The runtime allocates, tracks, reconciles after restart and collects
  Environments. Workflows reach them only through environment commands and
  `agent.run` sessions bound to an Environment; validators may probe the URL.
- Handoff (draft PR, local merge or discard) is an operator action.
- Services keep running after a run ends; the kill switch refuses new
  environment commands but does not stop running services. Released and
  handed-off Environments keep an audit record for 30 days after their resources
  are removed.
- Running services needs the qualified Supervisor (macOS 26 on Apple silicon).
- `postgres-template` is retired: the runtime no longer administers external
  databases or accepts `url_env`. Existing declarations fail admission rather
  than silently becoming `none`. A legacy row with a database reference remains
  tracked and refuses removal/handoff until the operator cleans up that database
  and clears the reference. No automatic migration drops external resources.

Why: a delivered diff or PR could not be tried by hand, and agent-created
worktrees had no owner for processes, ports or cleanup. Rejected: containers or
microVMs by default (worktrees plus the existing fence cover today's Projects; a container backend
is added when a Project needs it),
Environments owned by the Workflow run, and agent-created worktrees from
instructions.

The PostgreSQL template strategy was removed because administering an external
database adds credentials, client tooling and cleanup responsibilities the current
product does not need. File-owned SQLite copies keep resource ownership local.

## A Task is a brief: what to deliver, never how (ADR 0086)

- A Task definition has a title under 80 characters, a request of 1 to 3
  sentences under 500 characters (the deliverable, who it is for, the sources)
  and 1 to 5 one-line criteria under 160 characters each, checkable on the
  deliverable. How the work runs (phases, steps, attempts, review passes)
  belongs to the Workflow's instructions, or to the planner for adaptive work.
- The rule lives in domain admission for agent writes, with guidance in the
  `workflow-orchestration` skill and Rex's Preparation prompt. Create and
  update validate the final definition; partial update merges atomically
  before applying those bounds (ADR 0099).
- The server keeps its wider storage limits, so operator-written Tasks and
  existing Tasks stay valid and editable.

Why: agents copied their whole brief, including process and runtime rules,
into the request, so a Task read as a 2,500-character prompt instead of a
request the operator could scan and approve.
