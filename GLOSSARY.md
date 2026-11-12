# RushDino

Canonical vocabulary for the local AI workspace. `(planned; ADR n)` distinguishes
design intent from shipped behavior; [ARCHITECTURE.md](ARCHITECTURE.md) describes
ownership and lifecycle contracts.

## Language

### Organisation

**Main**:
The global chat for deliberate user messages; routes requests across Projects, selects teammates by role or does the work itself, and synthesizes their results into one answer. UI actions use Background sessions.
_Avoid_: Director, CEO, orchestrator

**Background session**:
A separate conversation for a UI action, preserving Main's draft, selection, transcript and queue. Receives its result once and takes no follow-up. A Project session is a request to Main's Project-scoped session; general sessions use the Operator prompt with an action-specific tool scope. Neither runs as Main: a general session's Caller token only reads, and a Project session's request keeps the agent tier inside its Project (ADR 0013, 0064).
_Avoid_: Hidden chat, side chat

**Project**:
Ongoing work with its own folders, Library, Specs, Project-scoped Main session, Tasks, Workflows and runs. It uses shared Agents; no Agent is assigned to it.

**PM**:
The coordination role (Rex in the Starter team). Main selects it for a request when coordination helps; it evaluates the request against the Project's documents and state, recommends steps, Workflows and teammates, and returns results to Main. The Task planner also acts in this role when it plans a phase. No PM is assigned to a Project; legacy PM assignments only drain their active runs.
_Avoid_: Project manager agent, lead

**Agent**:
A workspace-wide definition (prompt, model tier, tools, claim tags) reused through isolated sessions. Creating a Project does not create new Agent definitions.
_Avoid_: Employee, worker

**Write scope**:
An area a delegated teammate may change: its workspace, or the temporary directories shared by agent shells in one runtime home. Teammates do not write the same workspace concurrently; shells with access to shared temp take turns (ADR 0093).

**Model tier**:
A capability level (`fast`, `balanced`, `deep`) Main selects for delegated team work, defaulting to `fast`.
_Avoid_: Model level, model size

**Model selection**:
Main uses OpenAI `gpt-6.1-terra` by default and selects a Model tier when delegating to the team. Telegram shares Main's default provider/model resolution and agent runtime settings, with its own history and context. Chat and Settings do not offer a model choice; routing does not require TypeSafe or Jev.
_Avoid_: Model routing mode

**Security level**:
The operator's system-wide choice of shell authorization: Standard asks when needed, Auto Review uses independent risk-tiered review to approve routine bounded work and asks the operator when potentially unsafe or unclear, and Full Access removes shell approval and confinement.

**Reviewer**:
Independent Jev judgments of a proposed shell action's risk, operator authorization, target correspondence, the current request's action reference and effect clarity using the captured execution scope. Code combines typed answers into automatic allow, operator approval needed, or a clear denial; evidence, signals and the result are durable. It uses the TypeSafe connection, with no generative LLM fallback. A review failure is distinct from a denial.

**Background provider**:
The connected provider used for unattended work (cron, inbox, Project turns, Workflows and Background sessions). A Workflow keeps the provider it pinned.
_Avoid_: Background model

**Temperament**:
An Agent's permanent personality: one primary and at most one secondary trait, stored at creation and expressed as manner without reducing quality. Changing it requires replacing the Agent.
_Avoid_: Persona, mood

**Avatar**:
An Agent's uppercase display-name initial, falling back to its ID. Generated teammate drawings are retired; the branded Dino mascot remains separate.
_Avoid_: Icon, profile picture

**Starter team**:
Six shared Agents: Rex (coordination), Triceratops (review), Stego (research), Bronto (planning), Parasaur (writing), Ankylo (code). Empty homes receive the team; older homes receive Rex once if absent. Later removals stay removed.
_Avoid_: Default agents, preset herd

### Tasks and Workflows

**Task**:
A request in a Project, its completion criteria and its execution using one Workflow. The operator, an agent or a Task automation files it; the Workflow is selected automatically, pinned, or planned adaptively.
_Avoid_: Node, agent assignment

**Idea**:
A rough description the operator files instead of a written request. It starts a Task in Preparation; Rex turns it into a Proposal (ADR 0065).
_Avoid_: Draft, prompt

**Preparation**:
The stage before execution of a Task started from an Idea: Rex reads the named context, asks at most three questions in Needs you and proposes the Task. Execution starts only after the operator approves the Proposal (ADR 0065).
_Avoid_: Phase 0, planning phase

**Preparation question**:
A question Rex asks during Preparation, with suggested options; the operator answers or skips it so Rex uses its best guess. It belongs to the Task and survives a restart, unlike an input request (ADR 0065).
_Avoid_: Input request

**Proposal**:
What Preparation produces for approval: the request, the Done when criteria, an optional Workflow choice and what changed from the Idea. Approving it, edited or not, starts the Task; the planner chooses a Workflow if none was selected (ADR 0065).
_Avoid_: Plan, change proposal

**Done when**:
The operator-facing name of a Task's completion criteria. The Workflow validator checks the deliverables against them before the Task is done.
_Avoid_: Acceptance criteria

**Automation** (planned):
A schedule that starts unattended work, either a Job or a Task automation.
_Avoid_: Trigger, workflow trigger

**Job** (planned):
An Automation that runs one prompt in Main on each run and reports its result; it files no Task.
_Avoid_: Simple automation

**Task automation**:
An Automation that files a Task on each run with its selected Workflow.
_Avoid_: Workflow automation

**Workflow**:
A saved, fixed plan of validated scripts with explicit completion conditions that a Task follows step by step. An operator approves each version before a Task can use it. Adaptive work is not saved as a Workflow; it is a Task-local Adaptive workflow.
_Avoid_: Entire Task, individual node, Phase guide

**Fixed workflow**:
A Workflow whose scripts, dependencies and validators are approved before a run and remain stable during that run. A settled failure needs review and explicit recovery, not an improvised repair.

**Adaptive workflow**:
A Task-local process whose steps are discovered in bounded batches from observed outcomes, while its objective and final validator remain fixed. A Task chooses it ("Coordinator decides") and shows its progress; it is not saved or reused.

**Phase**:
An execution record for a Task. Adaptive execution can run several batches in one phase; verified completion of a batch completes the Task.

**Node**:
A bounded unit of work planned by an agent for a particular Task phase, with its own dependencies and result.

**Workflow script**:
An executable Workflow step, run confined, that transforms inputs into results through scoped commands, optionally handing one task to RushDino's own agent as an Agent run.

**Node validator**:
An executable check of a node's actual output against its acceptance criteria, producing a verdict and quoted evidence before dependents can see the output.

**Workflow validator**:
An executable check of the Workflow's integrated deliverables against the union of its process and Task criteria, producing a verdict and quoted evidence.

**Stage constraint** (planned):
A reusable, server-enforced set of required stages and QC gates bounding what the planner may produce for a Task.
_Avoid_: Playbook, Gate

**Environment**:
A runnable candidate of a Task phase (worktree, services, local URL and optional data) that outlives its Workflow run so the operator can try it before handoff; container and database-branch backends are deferred (ADR 0039).

**Execution graph**:
The connected nodes planned for one execution. Existing execution records may still use the historical Workflow name.

**Agent session**:
An isolated conversation and tool execution context using a shared Agent definition. Project-scoped Main sessions persist; a delegated teammate's session keeps its own Project binding, trace and result.

**Agent run**:
An isolated Agent session a Workflow script starts with `agent.run`: RushDino's own agent working on one task with the basic tools, writing only inside one workspace or Environment, on the Workflow's model (ADR 0056).

**Managed command**:
A RushDino management operation whose execution owner retains its intent and unresolved outcome independently of the agent's conversation summary. Admission of work is not completion of that work.

**Background process**:
A long-running shell command (a dev server, a watcher, a long test run) the server keeps after the `bash` call that started it, with `rushdino process start`: run like that agent's `bash` command, with bounded output to read and wait on, stopped on request, at the end of its lifetime, on the kill switch, a conversation reset or server stop (ADR 0060). Not a Workflow process execution (`exec.process`).

**Detached shell owner**:
A separate runtime worker that preserves an agent shell and its pending CLI calls while the server is replaced. Its durable result reconnects the suspended tool call; cancellation, the kill switch and active execution time limits still apply (ADR 0088).

**Caller token**:
The secret the server gives one agent `bash` command or Background process in `RUSHDINO_CALLER_TOKEN`, bound to that agent's run context; a `rushdino` call presenting it runs as that agent on the agent routes only (Main's also on the Main routes), and it stops working when the execution ends, its conversation is reset, the kill switch engages or its ordinary server-owned execution is lost on restart (ADR 0061, 0063). A tracked detached shell can reconnect after server replacement using its persisted digest and original Caller; its raw token remains only in the worker environment (ADR 0088).
_Avoid_: caller header

**Agent route**:
An API route marked `Agent` in the route table, which any Caller token may call; every other route is the operator's, or a Main route, and refuses other tokens with `operator_only` (ADR 0063).

**Main route**:
An API route marked `Main` in the route table: workspace management (Projects, agents, skills, sessions, run abort, Environments, reusable Workflows, config) that only Main's own Caller token may call besides the operator. Main is actor `main` at delegation depth 0 in a turn started as Main's in one of the operator's chats (desktop, a general session, a private Telegram chat, or the Project Main session serving one); a teammate, delegate, Workflow session, Project agent, inbox or scheduled turn, or Background session gets `operator_only`, and Main in a Project stays bound to it (ADR 0064).

**Launch token**:
A one-time secret, valid for two minutes, that `rushdino open` gets from the signed API and puts in the web workspace link (`?launch=`); opening the link spends it and starts a Browser session (ADR 0063).
_Avoid_: login link, magic link

**Browser session**:
The signed, expiring credential the web listener (or the loopback dev gateway) issues when a Launch token is spent. The browser keeps it in origin-scoped storage and explicitly attaches it to API requests or the dictation WebSocket; cookies grant no authority. Never a Caller token, never accepted on the API listener (ADR 0063).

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
A deliberately written file (Spec, decision, research note, upload) in a Project's managed or linked folders, treated as a Project source of truth. The kind of Knowledge that always belongs to a Project and wins over a fact.
_Avoid_: note

**Glossary**:
A Project Document defining its canonical terms; it remains an ordinary searchable Library file.

**Decision**:
A Document recording a hard-to-reverse choice, alternatives and reasons. Agents write it without approval; the operator can revert it.
_Avoid_: ADR (inside a Project)

**Library**:
Former name for a Project's Documents; folded into Knowledge (ADR 0052). Code, API and UI still use it.
_Avoid_ in new text: say Documents, or Knowledge

**Part**:
An ordered Library group of Documents, numbered only for display (planned; ADR 0011).
_Avoid_: Section, Chapter

**Knowledge**:
What the workspace knows about its work, in a global layer and one layer per Project (ADR 0052): Documents (a Project's files, sources of truth) and facts (relations the knowledge graph derives from conversations, Runs and Documents, potentially stale or wrong). A Document wins over a fact. The global layer holds facts only.
_Avoid_: memory (Memory is about the user and past work, not Project sources)

**Memory**:
The retained connections between past conversations, feedback, Documents and their context that help the agent respond to the present request; it includes source evidence and derived Knowledge. One store for the workspace, shared by Main and every teammate: no member keeps a private Memory, and Project scope narrows what is relevant, not who may read it.

**Memory layer**:
One of the two parts every Memory search returns, also marked on each history result: the Project layer (a Project's own Memory and conversations, which apply only there and win for its work) and the global layer (Memory about the user and general conversations, across all work).

**Memory evidence**:
An original message, feedback item or specific Document version that supports a remembered claim and lets the operator trace it back to its source.

**Short-term memory**:
New, recently used or frequently used Memory kept readily available for ongoing work.

**Long-term memory**:
Less frequently used Memory retained with its context and evidence and available for recall; this classification does not imply greater authority or importance.

**Memory context**:
The user and agent environment in which information applies, including its Project, interaction and feedback relationships; changes to that context remain part of its history.

**Recall hint**:
A short, ephemeral pointer placed just before the user's message when Memory or a Library clearly relates to it: at most one Memory item and one Library document, each cut short, with the command to read further. Memory and Knowledge are never imported up front (ADR 0051).

**Repo map**:
A budgeted outline of a code folder from `rushdino repo map`: its folders with file counts, then its most relevant files with their top-level functions, types and methods and their line numbers. An agent asks for it; it is never placed in a turn (ADR 0059).

**Dreaming**:
Periodic overnight or idle background pass, the only writer of derived Memory and Guidance items: it distills Observations, organizes Memory and its short-term or long-term classification, preserves evidence and history, and measures, retires or reverts its own changes. It applies changes within one Project itself, with undo, and asks approval for what reaches everyone. A global dream owns global Memory and Guidance; each Project's dream owns its Project Memory and Guidance, marks outdated Library notes and repairs links. Replaces Learning reviews and lessons, which are removed.

**Pinned instruction**:
An explicit user instruction or correction that reaches briefs and Main's context verbatim without waiting for Dreaming, scoped to a Project or global; a newer one on the same claim key supersedes it. Only the user edits or removes it; Dreaming never rephrases, merges or retires it.

**Isolated Project**:
A Project whose dream raises no Observations about the user to the global scope; its own Project Memory and Guidance still learn.

**Observation**:
An immutable record a dream extracts from a turn in the day's messages or work that carries feedback (a user correction or instruction, a rejected approval, a Verifier failure or failed tool), linked to that turn and its speaker's provenance; foreground work writes none.

**Raised Observation**:
A global copy of a Project user Observation about the user, restated by the Project's dream without the Project's entities, for the global dream. Raised from one Project, its claim stays in that Project's Memory and the global record waits; once the user states it in Main it applies, and seen under two Projects it is proposed for approval, labeled with them. It never supports global Guidance.

**Guidance item**:
One learned instruction in the form "when ‹condition›, ‹action›" with a target, evidence and Issue, admitted once it passes a comprehension test (the runtime prompt applies it to a held-out episode and not to a near-miss; it is dropped after two failed rephrases). The Dreamer applies items for one Project, or for a shared Agent, skill or tool there, itself with undo; items for Main, the team or across Projects wait for operator approval in the dream journal. Applied items reach prompts from the next Epoch. Dreams measure items, revert harmful ones, retire weak ones and keep each scope within its Guidance budget.
_Avoid_: Lesson

### Quality and improvement

**Verifier**:
An agent independent of the executor that scores Run output against its criteria.

**Span**:
A timed trace-tree step, from Main to one LLM or tool call.

**Purpose**:
Why an LLM call occurred (`chat`, `tool_loop`, `compaction`, `kg_extraction`, ...), recorded on its Span and retained with its Epoch in daily rollups.

**Issue**:
Similar failures grouped under one key with occurrence count and evidence runs, globally or per Project.
_Avoid_: Bug, incident

**Improvement**:
A proposed/applied skill, prompt, Memory, Guidance or preference change with evidence and revert.

**Context compaction**:
Summarizing older model context while retaining the full stored chat transcript and the latest exchange. Compaction invalidates earlier context-window measurements while keeping the owner's prompt contract: interactive chats refresh their Epoch, and agent-owned or frozen Workflow bindings stay intact during idle maintenance. Idle sessions throughout the system use Settings → General's enabled state, inactivity period and context threshold (default: enabled, 45 minutes, no minimum context occupancy); active or waiting work postpones it.

**Epoch**:
A conversation's snapshot of instructions, skill/agent indexes and Project context. It is created when the conversation starts and refreshed at compaction, context reset or automatic idle/Dreaming maintenance for user conversations. Active work and unfinished Task Plans defer automatic refresh; agent-owned and frozen bindings stay with their execution owner, and a running turn keeps its snapshot. Memory retrieval reads current data independently.

### Experiments

**Experiment**:
A name, the inputs the operator runs (typed or a Suite's) and the models (a provider profile and one of its models) its Trials compare.
_Avoid_: Variant

**Trial**:
One input executed once with one model through the current harness (the Epoch current when it was queued, Main's tools, installed skills, live compaction), in its own conversation and workspace copy.
_Avoid_: Replay, A/B split

**Suite**:
Saved, versioned inputs with their tool and CLI fixtures and first-run web-response fixtures, run with an Experiment's models.
_Avoid_: Benchmark, eval set

**CLI fixture**:
A recorded answer (stdout, stderr, exit code) a Trial gives for the `rushdino` commands that match it; a command no CLI fixture matches fails without reaching the server (ADR 0055).
_Avoid_: CLI mock, command stub

**Drift run**:
A scheduled Suite run with Main's default model. The operator creates/enables its schedule; results are for review only.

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
A named, typed operation an open Studio offers to the agents in its session (ADR 0035). Agents cannot call one until Studios get their own agent mechanism (ADR 0045).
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


**Update maintenance**:
A short admission lease used by the managed service to check that work is idle
before replacing its backend. Existing work is not cancelled; the lease expires
if the update owner disappears.

**User notification**:
A durable intent to deliver a progress update or a canonical outcome to its originating conversation. A private Telegram binding determines where it is delivered; it does not select another chat or merge model history.

**Unconfirmed delivery**:
A Bot API send whose remote acceptance is not confirmed. It may already have arrived and is excluded from automatic retry; the canonical reply remains available in RushDino (ADR 0091). MTProto instead retries with its persisted Telegram random ID (ADR 0092).

**Telegram delivery identity**:
The immutable bot, peer, topic, payload, transport and (for MTProto) random ID bound
before an outgoing send. Retries preserve this identity across process restarts;
changing transports does not create a second attempt through another protocol (ADR 0092).
