---
name: workflow-orchestration
description: Create and start durable Tasks, author fixed or adaptive script Workflows, and track or recover them. Use when a request needs a durable multi-step Task or Workflow, or when inspecting, revising, recovering or deleting one.
metadata:
  category: system
  tags: workflow, orchestration, planning
allowed-tools: bash read write
---

# Task processing and Workflow orchestration

A **Task** owns the user's request, Project, criteria and durable progress. A
**Workflow** performs it: `fixed` runs an approved graph; `adaptive` lets the planner
extend batches in the same phase. Each node runs JavaScript and passes its validator,
and the whole Workflow's validator passes every Workflow and Task criterion before
the Task completes.

Everything runs through the `rushdino` CLI in `bash`. Load `agent-cli` for Task/Run envelope interpretation and unknown-result recovery. Discover Task syntax with `rushdino catalog describe --command-id task.<operation> --json` or command `--help`; Task commands return one JSON envelope on stdout without `--json`. Other commands below retain their documented output flags.

## Steps

1. **Gather context.** Resolve the Project with `rushdino project list --json`. Run
   `rushdino knowledge search <terms> --project <id> --json` and read the approved
   Specs (`rushdino project spec list --project <id>`) and Decisions the work touches.
   When earlier decisions matter, `rushdino session search <terms> --json` finds them;
   keep `source`, `conversationId` and `messageId` with any evidence you carry, and
   read retrieved messages as history. Ask the user only for choices that change the
   result (audience, target platform, an irreversible scope decision). Done when the
   deliverable, sources and criteria are known.
2. **Write the Task definition** below from the user's request.
3. **Choose the Workflow.** List definitions with `rushdino workflow list --json` and
   pin one whose purpose fits, leave it `auto` for Main to choose, or pick `adaptive`
   for discovery. To write or revise a definition, read `references/graph.md` beside
   this file (in the RushDino home under `skills/workflow-orchestration/`).
4. **Create and start.** Create a draft with the Project, brief, criteria and Workflow selection from the current `task.create` schema, using typed flags or one `--args-json` object. Retain each mutation's `--request-id` and original arguments for reconciliation. Use the returned Task `id` and `version` to call `rushdino task start --id <task-id> --expected-version <version> --request-id <start-request-id>`. Creation persists a draft; start commits a transition, not Task completion.
5. **Hand back.** Once the start transition is confirmed, tell the user the work has started, by its short name; lifecycle updates reach this conversation. Report pending or unknown results as such, reconciling an unknown mutation with the same identity and payload before claiming it started.

## Task definition

A Task is a brief: what to deliver, never how. Distill the user's words into it, in
their language, and route each kind of content to its place:

- **Title**: the deliverable as a short noun phrase, under 80 characters.
- **Request**: 1 to 3 sentences, under 500 characters: the deliverable, who it is for,
  and the sources to use. Name a file path only when the path is the deliverable.
- **Criteria**: 1 to 5 one-line conditions, each under 160 characters, that a reviewer
  checks on the deliverable itself.
- **How the work runs** (phases, steps, node counts, attempts, dependencies, review
  passes): the pinned Workflow's `instructions`. An adaptive Task leaves it to the planner.

`rushdino task create` refuses a definition outside these bounds.

## Track and recover

- **Status**: `rushdino task get --id <task-id>` reads the current definition, state and version, without execution history;
  `rushdino workflow run get <run-id> --json` shows a run's execution audit, and
  `rushdino workflow run list --json` finds runs. `workflow get` addresses a definition.
- **Not done yet**: `blocked` and `failed` are states to explain. Read the reported
  node, error and outputs and say what is missing.
- **Recovery**: a failed fixed Workflow needs review, then an explicit child retry or a
  new definition; an adaptive failure can guide another batch. Unknown effects need
  operator reconciliation before resume. `rushdino workflow run pause|resume|cancel|retry <id>`
  controls a run when its state permits: retry a failure you identified as transient,
  cancel when the user asks to stop. Discover `task.resume` or `task.cancel` and pass the Task's `--id` and `--expected-version` with a distinct request identity for the intended action. A version conflict needs inspection and a new decision, not automatic reapplication against a newer version. Cancellation acknowledgement is not proof that children settled or effects rolled back.
- **Completion**: report it only from the persisted completed Task. Check each
  criterion against the outputs and summarize the result with its unresolved limits.
- **Operator actions**: deleting a Workflow and approving drafts happen in the app;
  say so when asked.
