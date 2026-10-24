# RushDino

Canonical vocabulary for the local AI workspace. `(planned; ADR n)` distinguishes
design intent from shipped behavior; [ARCHITECTURE.md](ARCHITECTURE.md) describes
ownership and lifecycle contracts.

## Language

### Organisation

**Main**:
The global chat for deliberate user messages; routes requests and allocates work across Projects. UI actions use Background sessions.
_Avoid_: Director, CEO, orchestrator

**Background session**:
A separate conversation for a UI action, preserving Main's draft, selection, transcript and queue. Receives its result once and takes no follow-up. Project sessions use their PM; general sessions use the Operator prompt with an action-specific tool scope.
_Avoid_: Hidden chat, side chat

**Project**:
Ongoing work with its own folders, Library, scoped Main session, shared Agents, Playbooks and runs.

**PM**:
A shared Agent assigned to a Project's persistent session: reads its documents and state, evaluates requests, delegates to shared specialists, builds or reuses Workflows and reports to Main or the originating Background session. It picks up every Task in its Project, including those a Task automation files (planned), and runs it on a chosen Workflow or by coordinating specialists adaptively.
_Avoid_: Project manager agent, lead

**Agent**:
A workspace-wide definition (prompt, model tier, tools, claim tags) reused through isolated sessions. Creating a Project does not create new Agent definitions.
_Avoid_: Employee, worker

**Model tier**:
Required capability (`fast`, `balanced`, `deep`), resolved within the run's provider. A pinned model wins; with neither, the Agent uses the run's model.
_Avoid_: Model level, model size

**Model selection**:
Main's per-turn model/effort choice: `manual` uses the chat picker; `auto` lets Jev choose a Model tier and effort, falling back to the provider's seed model.
_Avoid_: Model routing mode

**Background provider**:
The profile for unattended work (cron, inbox, PM turns, Workflows, Telegram, Background sessions): the last Main request's named profile if it resolves, otherwise the first resolving profile. Jev chooses tier/effort within it.
_Avoid_: Background model

**Temperament**:
An Agent's permanent personality: one primary and at most one secondary trait, stored at creation, expressed as manner without reducing quality, and drawn by its Avatar. Changing it requires replacing the Agent.
_Avoid_: Persona, mood

**Avatar**:
An Agent's dinosaur SVG and five-second looping Lottie animation, generated from its Temperament and anatomy-checked by `avatar`. The app animates it only while work runs.
_Avoid_: Icon, profile picture

**Starter team**:
Six shared Agents: Rex (PM), Triceratops (review), Stego (research), Bronto (planning), Parasaur (writing), Ankylo (code). Empty homes receive the team; older homes receive Rex once if absent. Later removals stay removed.
_Avoid_: Default agents, preset herd

### Tasks and Workflows

**Task**:
A request, its completion criteria and its progress through one or more processing phases. A user's message or a Task automation (planned) files it; its Project's PM always picks it up.
_Avoid_: Node, agent assignment

**Automation** (planned):
A schedule that starts unattended work, either a Job or a Task automation. Shipped cron runs target an Agent turn or admit a Workflow directly.
_Avoid_: Trigger, workflow trigger

**Job** (planned):
An Automation that runs one prompt in Main on each run and reports its result; it files no Task.
_Avoid_: Simple automation

**Task automation** (planned):
An Automation that files a Task on each run, optionally naming the Workflow to use. The PM still picks it up and may adapt or decline it.
_Avoid_: Workflow automation

**Workflow**:
A reusable process for a Task phase, organizing work and defining its completion conditions. Fixed and adaptive execution with scripts and validators is planned.
_Avoid_: Entire Task, individual node

**Fixed workflow** (planned):
A Workflow whose steps, dependencies and completion gates are defined before a run and remain stable during that run. Its reviewed versions can be reused.

**Adaptive workflow** (planned):
A Workflow whose steps are progressively discovered and revised from observed outcomes, while its objective and completion conditions remain explicit.

**Phase**:
One application of a Workflow to a Task. Its result informs which Workflow should run next or whether the Task meets its completion criteria.

**Node**:
A bounded unit of work planned by an agent for a particular Task phase, with its own dependencies and result.

**Workflow script** (planned):
An executable Workflow step that transforms inputs into results, optionally using coding-agent sessions.

**Node validator** (planned):
A check of a node's actual output against its acceptance criteria, producing a verdict and supporting evidence.

**Workflow validator** (planned):
A check of the Workflow's integrated deliverables against its overall completion criteria, producing a verdict and supporting evidence.

**Coding-agent session**:
A coding task carried out by an external Coding agent, with its own execution context and result. The code specialist (Ankylo in the Starter team) may direct several at once, each on any Coding agent installed on the machine (planned).

**Coding agent**:
An external coding CLI that runs Coding-agent sessions: Claude Code today; others installed on the machine, such as Codex, are planned.

**Execution graph**:
The connected nodes planned for one execution. Existing execution records may still use the historical Workflow name.

**Workflow template**:
A legacy reusable execution graph with fixed nodes and configurable inputs.

**Agent session**:
An isolated conversation and tool execution context using a shared Agent definition. Project Main sessions persist; execution sessions belong to one node attempt.

**Function**:
A named server-registered Workflow step with validated JSON input and output. Current functions copy JSON or read/search the bound Project Library.
_Avoid_: Script, tool

**Run**:
One tracked/traced execution: an agent request, delegation or Workflow run. This is the meaning used by runtime runs, `/api/runs` and Project Activity.

**Workflow run**:
One execution of a Workflow for a particular Task phase. Historical standalone graph runs remain execution records.

**Activity**:
Work visible on a Project: a Run.

### Specs and documents

**Spec**:
A living Document defining an area's goal, scope and acceptance criteria. Its approved revision constrains Workflows and supplies Verifier criteria until the operator retires it.
_Avoid_: Requirements doc, PRD, ticket

**Spec revision**:
An immutable Spec version. Changes to an approved Spec require a proposed new revision; each Workflow records the revisions it works against.
_Avoid_: Change proposal, delta

**Spec drift**:
An Issue raised when a Run's output departs from an approved Spec revision it touched without a new revision.

**Document**:
A deliberately written file (Spec, decision, research note, upload) treated as a Project source of truth.
_Avoid_: Knowledge, note

**Glossary**:
A Project Document defining its canonical terms; it remains an ordinary searchable Library file.

**Decision**:
A Document recording a hard-to-reverse choice, alternatives and reasons. Agents write it without approval; the operator can revert it.
_Avoid_: ADR (inside a Project)

**Library**:
A Project's Documents in a writable managed folder and read-only linked folders. Managed Documents will be arranged in Parts (planned).
_Avoid_: Docs store, knowledge base

**Part**:
An ordered Library group of Documents, numbered only for display (planned; ADR 0011).
_Avoid_: Section, Chapter

**Knowledge**:
Facts/relations extracted from conversations, Runs and Documents. Derived and potentially stale or wrong; never overrides a Document.
_Avoid_: Document, memory

**Memory**:
The retained connections between past conversations, feedback, Documents and their context that help the agent respond to the present request; it includes source evidence and derived Knowledge (planned).

**Memory evidence**:
An original message, feedback item or specific Document version that supports a remembered claim and lets the operator trace it back to its source (planned).

**Short-term memory**:
New, recently used or frequently used Memory kept readily available for ongoing work (planned).

**Long-term memory**:
Less frequently used Memory retained with its context and evidence and available for recall; this classification does not imply greater authority or importance (planned).

**Memory context**:
The user and agent environment in which information applies, including its Project, interaction and feedback relationships; changes to that context remain part of its history (planned).

**Memory snapshot**:
The short-term Memory supplied for the current conversation scope, retained until compaction or reset; global Memory is always included and Project Memory follows the active or requested Project (planned).

**Dreaming**:
Periodic overnight or idle background pass, the only writer of derived Memory and Guidance items: it distills Observations, organizes Memory and its short-term or long-term classification, preserves evidence and history, and measures, retires or reverts its own changes (planned). A global dream owns global Memory and Guidance; each Project has its own dream that owns its Project Memory and Guidance and proposes Library changes.

**Pinned instruction**:
An explicit user instruction or correction that reaches briefs and Main's context verbatim without waiting for Dreaming, scoped to a Project or global; a newer one on the same claim key supersedes it. Only the user edits or removes it; Dreaming never rephrases, merges or retires it.

**Isolated Project**:
A Project whose dream raises no Observations about the user to the global scope, set with `isolated` on the Project; its own Project Memory and Guidance still learn.

**Observation**:
An immutable record a dream extracts from a turn in the day's messages or work that carries feedback (a user correction or instruction, a rejected approval, a Verifier failure or failed tool), linked to that turn; foreground work writes none (planned).

**Raised Observation**:
A global copy of a Project user Observation about the user, restated by the Project's dream without the Project's entities, for the global dream. Raised from one Project, its claim stays in that Project's Memory and the global record waits; once the user states it in Main it applies, and seen under two Projects it is proposed for approval, labeled with them. It never supports global Guidance.

**Guidance item**:
One learned instruction in the form "when ‹condition›, ‹action›" with a target, evidence and Issue, proposed by a dream once it passes a comprehension test (Main's prompt applies it to a held-out episode and not to a near-miss; it waits for a second episode, and is dropped after two failed rephrases), and approved by the operator in the dream journal; approved global items reach Main's system prompt from its next Epoch. Dreams measure Main's items, revert harmful ones and retire weak ones, and keep each scope's Guidance within `dreaming.guidance_budget_chars`. Replaces Learning lessons, which are removed.
_Avoid_: Lesson (for the planned model)

### Quality and improvement

**Verifier**:
An agent independent of the executor that scores Run output against its criteria.

**Span**:
A timed trace-tree step, from Main to one LLM or tool call.

**Purpose**:
Why an LLM call occurred (`chat`, `tool_loop`, `compaction`, `kg_extraction`, ...), recorded on its Span and retained with its Epoch in daily rollups.

**Issue**:
Similar failures grouped with occurrence count, affected Agents/Playbooks and evidence runs.
_Avoid_: Bug, incident

**Improvement**:
A proposed/applied skill, prompt, memory, preference or Playbook change with evidence and revert.

**Epoch**:
A conversation's snapshot of instructions, skill/agent indexes and Project context. It is created when the conversation starts and refreshed after successful compaction or context reset; the running turn keeps its snapshot. Memory retrieval reads current data independently.

### Experiments

**Variant**:
An immutable Trial configuration: model, prompt-layer overrides, skill/tool subsets and compaction settings.

**Experiment**:
A named set of Variants and operator-selected inputs.

**Trial**:
One input executed once against one Variant, in its own conversation and workspace copy.
_Avoid_: Replay, A/B split

**Suite**:
Saved, versioned inputs and first-run web-response fixtures, run against Variants as an Experiment.
_Avoid_: Benchmark, eval set

**Drift run**:
A scheduled Suite run against current configuration. The operator creates/enables its schedule; results are for review only.

### Studios

**Studio**:
A local app, agent-built and operator-permitted, that runs sandboxed inside RushDino for one kind of work, optionally bound to a Project per Studio session (ADR 0035).
_Avoid_: Space, mini-app, plugin, canvas

**Studio revision**:
One immutable version of a Studio's manifest and bundle; revisions that widen permissions wait for operator approval (ADR 0035).
_Avoid_: Studio version, build

**Studio bridge**:
The only channel between a Studio and RushDino, admitted against the Studio's approved permissions: storage, published state, agent messages, Studio actions and the bound Project's managed files (ADR 0035).
_Avoid_: Studio API, SDK

**Studio action**:
A named, typed operation an open Studio offers to the agents in its session through `studio_action` (ADR 0035).
_Avoid_: Studio tool, command

**Studio session**:
The conversation for one Studio and one Project, or the Studio with no Project, where the operator, the open app and agents work together (ADR 0035).
_Avoid_: Studio chat, app session

### Plugins

**Plugin**:
A locally installed versioned package RushDino authors for itself, with Contributions and a permissions manifest (planned).
_Avoid_: Extension, add-on, module

**Extension point**:
A Plugin slot (tool, hook, verifier, evaluator, trigger, Workflow node type, ...) with its own contract and risk tier (planned).
_Avoid_: Hook point, slot

**Contribution**:
One addition at exactly one Extension point (planned).
