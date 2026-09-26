# RushDino

A local AI workspace where agents carry out the user's work across projects, with quality control, tracing, and self-improvement.

## Language

### Organisation

**Main**:
The global main chat that receives the user's requests, routes them to projects, and allocates budget across projects.
_Avoid_: Director, CEO, orchestrator

**Project**:
A unit of ongoing work with its own folders, conversation, pinned Playbooks, and runs.

**PM**:
The agent driving a Project's conversation; it splits requests, delegates to agents, and builds Plans.
_Avoid_: Project manager agent, lead

**Agent**:
A worker definition (prompt, model, tools, claim tags) that PMs delegate tasks to.
_Avoid_: Employee, worker

### Planning

**Plan**:
A dependency graph of agent tasks that the PM builds and revises while working; each revision is immutable.
_Avoid_: Dynamic workflow, workflow

**Playbook**:
A versioned, reusable process of required Stages, Gates, criteria, and input slots that constrains a Plan.
_Avoid_: Fixed workflow, template

**Stage**:
A required, ordered step of a Playbook, inside which the PM plans freely.

**Gate**:
A quality check between Stages that must pass before the next Stage starts.

**Run**:
One execution of a Plan, with or without a Playbook; a scheduled run admits a new Plan copied from its source Plan.

**Activity**:
Any piece of work visible on a Project: a direct delegation or a Run.

### Quality and improvement

**Verifier**:
An agent, independent of the executor, that scores a Run's output against its criteria.

**Span**:
One timed step in the trace tree of a request, from Main down to a single LLM or tool call.

**Purpose**:
Why an LLM call was made (`chat`, `tool_loop`, `compaction`, `kg_extraction`, ...); recorded on its Span and kept with its Epoch in the daily rollups.

**Issue**:
A group of similar failures, with occurrence count, affected agents or Playbooks, and evidence runs.
_Avoid_: Bug, incident

**Improvement**:
A proposed or applied change to a skill, prompt, memory, preference, or Playbook, with its evidence and revert.

**Epoch**:
The snapshot of prompts, skills, and memory an agent loads at a boundary and keeps until the next one.

### Experiments

**Variant**:
An immutable bundle of model, prompt layer overrides, skill subset, tool subset, and compaction settings that a Trial runs with.

**Experiment**:
A named set of Variants and the inputs the operator runs against them.

**Trial**:
One input run once against one Variant, in its own trial conversation, on its own copy of the workspace.
_Avoid_: Replay, A/B split

**Suite**:
A saved, versioned set of inputs, with the web responses its first run recorded as fixtures, run against any Variants as one Experiment.
_Avoid_: Benchmark, eval set

**Drift run**:
A Suite run a schedule starts against the current configuration; the operator creates and enables the schedule, and the results are for review only.

### Plugins

**Plugin**:
A locally installed, versioned package that RushDino authors for itself, made of one or more Contributions and a manifest of the permissions they need.
_Avoid_: Extension, add-on, module

**Extension point**:
A slot RushDino defines for Plugins to fill (tool, hook, verifier, evaluator, trigger, Plan node type, ...), each with its own contract and risk tier.
_Avoid_: Hook point, slot

**Contribution**:
One thing a Plugin adds at exactly one Extension point.
