# RushDino

A local AI workspace where agents carry out the user's work across projects, with quality control, tracing, and self-improvement.

## Language

### Organisation

**Main**:
The global main chat for messages the user deliberately sends; it routes those requests to projects and allocates budget across projects. UI actions run in separate background sessions.
_Avoid_: Director, CEO, orchestrator

**Background session**:
A conversation of its own in which a UI action runs, so that Main's draft, selection, transcript and queue stay as they are; its result is delivered to it once and it takes no follow-up message. A Project's background session runs through its PM; a general one, such as a machine review, runs the Operator prompt with a tool scope fixed by its action.
_Avoid_: Hidden chat, side chat

**Project**:
A unit of ongoing work with its own folders, Library, assigned PM, team, pinned Playbooks, and runs.

**PM**:
The persistent agent assigned to one Project; it initializes the Project, manages its specialists, splits requests, delegates work, builds Plans, and reports to the originating session (Main for manually sent requests, a background session for UI actions).
_Avoid_: Project manager agent, lead

**Agent**:
A worker definition (prompt, model tier, tools, claim tags) that PMs delegate tasks to.
_Avoid_: Employee, worker

**Model tier**:
How much capability an Agent's work needs (`fast`, `balanced` or `deep`), resolved to a concrete model of the provider selected for the run when the Agent runs. A pinned model name wins over it; with neither, the Agent uses the run's model.
_Avoid_: Model level, model size

**Model selection**:
How Main's chat turns choose a model and reasoning effort: `manual` uses the chat picker's choice, `auto` has Jev pick a Model tier and an effort for each message and falls back to that provider's seed model when it cannot.
_Avoid_: Model routing mode

**Background provider**:
The provider profile unattended work (cron, the agent inbox, Project PM turns, Plans, Telegram, background sessions) runs on: the profile of the last Main chat request that named one, else the first profile that resolves. Jev picks the Model tier and effort within it.
_Avoid_: Background model

**Temperament**:
The personality an Agent is given once, when it is created: one primary trait and at most one secondary trait, stored on the Agent, written into its instructions as manner and never as lower quality, and drawn by its Avatar. It never changes; a different personality means removing the Agent and creating a new one.
_Avoid_: Persona, mood

**Avatar**:
The drawing (SVG) and 5-second looping animation (Lottie) of a dinosaur Agent, made by the `avatar` skill from the Agent's Temperament and checked by the skill's anatomy script.
Its Lottie file is served at `GET /api/agents/:id/avatar.lottie.json` from `avatars/<name>.lottie.json` in the Agent's workspace, and the app plays it only while the Agent has work running.
_Avoid_: Icon, profile picture

**Starter team**:
The five Agents a home with no teammates starts with, one for each reference Avatar but Rex: Triceratops (review), Stego (research), Bronto (planning), Parasaur (writing) and Ankylo (code). Rex is not a teammate: each Project's PM takes Rex's manner and Avatar. A home with any teammate keeps its team as it is, so one the user removed stays removed.
_Avoid_: Default agents, preset herd

### Planning

**Plan**:
A dependency graph of agent tasks that the PM builds and revises while working; each revision is immutable.
_Avoid_: Dynamic workflow, workflow

**Playbook**:
A versioned, reusable process of required Stages, Gates, criteria, and input slots that constrains a Plan (planned; ADR 0002).
_Avoid_: Fixed workflow, template

**Stage**:
A required, ordered step of a Playbook, inside which the PM plans freely (planned; ADR 0002).

**Gate**:
A quality check between Stages that must pass before the next Stage starts (planned; ADR 0002).

**Function**:
A named, server-registered step that a Plan node runs instead of an agent; it reads the Project's Library and writes only inside the managed folder (planned; ADR 0012).
_Avoid_: Script, tool

**Run**:
One execution the runtime tracks and traces: a request an agent answers, a delegation, or a Plan run. The runtime's runs, `/api/runs` and Project Activity use this meaning.

**Plan run**:
One execution of a Plan, with or without a Playbook; a scheduled run admits a new Plan copied from its source Plan.

**Activity**:
Any piece of work visible on a Project: a Run.

### Specs and documents

**Spec**:
A living Document stating the goal, scope, and acceptance criteria of one feature or area of a Project; its approved revision constrains Plans and supplies the Verifier's criteria until the operator retires it.
_Avoid_: Requirements doc, PRD, ticket

**Spec revision**:
One immutable version of a Spec; a change request that alters an approved Spec is proposed as a new revision, and each Plan records the revisions it worked against.
_Avoid_: Change proposal, delta

**Spec drift**:
An Issue raised when a Run's output departs from an approved Spec revision it touched without a new revision.

**Document**:
A file the operator or an agent writes on purpose (Spec, decision, research note, upload) and that a Project treats as a source of truth.
_Avoid_: Knowledge, note

**Glossary**:
The one Document per Project that defines its canonical terms; always pinned.

**Decision**:
A Document recording a hard-to-reverse choice, its alternatives, and why; agents write it without approval and the operator can revert it.
_Avoid_: ADR (inside a Project)

**Library**:
A Project's collection of Documents: a RushDino-managed folder agents write to, plus linked Project folders agents only read from; planned: the managed Documents are arranged in Parts.
_Avoid_: Docs store, knowledge base

**Part**:
An ordered group of Documents in a Project's Library, numbered only when displayed (planned; ADR 0011).
_Avoid_: Section, Chapter

**Pinned Document**:
A Document the Project's agents load into context at each Epoch boundary; the Glossary and the criteria and changed sections of every approved Spec are pinned automatically.

**Knowledge**:
Facts and relations extracted automatically from conversations, Runs, and Documents; derived, so it can be stale or wrong and never overrides a Document.
_Avoid_: Document, memory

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
The snapshot of prompts, skills, and memory an agent loads at a boundary and keeps until the next one: for a conversation, its next message after a change, unless only its own agent made the change and the provider still caches the prompt; a request already running keeps its Epoch.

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
A locally installed, versioned package that RushDino authors for itself, made of one or more Contributions and a manifest of the permissions they need (planned).
_Avoid_: Extension, add-on, module

**Extension point**:
A slot RushDino defines for Plugins to fill (tool, hook, verifier, evaluator, trigger, Plan node type, ...), each with its own contract and risk tier (planned).
_Avoid_: Hook point, slot

**Contribution**:
One thing a Plugin adds at exactly one Extension point (planned).
