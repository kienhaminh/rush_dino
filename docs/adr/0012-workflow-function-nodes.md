# Workflow nodes can run a function instead of an agent

Status: superseded by [0024](0024-shared-agents-and-typed-workflow-sessions.md); function nodes retired by [0036](0036-retire-graph-schema-v2-v3.md)

## Context

Workflow graph schema v2 admits one capability, `agent`. A node is one provider call with no tools: `prepare_workflow_node` sends `tools: None`, and an attempt fails if the provider returns tool calls. A node therefore cannot read a Document, list the Library or write a file, even though many Workflow steps are exactly that (collect the files a release touches, list the Documents in a Part, assemble a report). Today the PM does them in its own conversation, outside the Workflow, where no node, criterion or Verifier covers them.

`GLOSSARY.md` already lists "Workflow node type" as an extension point, and the graph schema notes that a new capability is a schema and executor contract change.

## Decision

Add a second capability, `function`, in graph schema v3. The server parses v2 and v3; existing v2 revisions stay valid and are never rewritten.

- **Shape.** A `function` node carries `function`, a registry id such as `release.collect`, and an optional `arguments` object bounded in size. It has no `agentId`. `instructions` stays required and is the plain-language description the operator reads. `dependsOn`, `inputs`, `outputs`, `covers`, `timeoutSeconds` and `maxAttempts` mean what they do today, as do the attempt lifecycle, the 126-attempt cap and the kill-switch race. The result is text, like an agent's. The server-added `__verify` node stays an agent node.
- **Registry.** Functions are registered in the server, each with its argument schema, output shape and a risk tier in the ADR 0004 sense. A reference the registry does not know is rejected at admission as `function_unknown`. The first registry is built in; Plugins filling the Workflow node type extension point come later.
- **Authority in v1.** A function may read the Project's Library, managed and linked, within the Project scope of its Run. It may write only inside the managed folder, and never to an approved Spec file or `glossary.md`. It has no shell, no network, no linked-folder writes and no model call. Each write is atomic (temporary file, then rename) and recorded as a document version keyed by the attempt before the attempt completes. Writes need no approval, for the same reason agent-written Documents need none: the operator can revert them. Anything with wider authority goes through approval at admission.
- **Budget.** A function attempt reserves no tokens or cost and counts toward no Agent's auto-pause. It still takes an attempt slot and its `maxAttempts`.
- **Unknown outcome.** If the server restarts or the deadline passes mid-attempt, the attempt becomes `unknown` as today. Settlement has nothing to hold, and discarding a function attempt settles zero. Re-running is safe only because a function declares itself idempotent and writes by attempt id, so a rerun replaces instead of duplicating.
- **Trace.** A function attempt is a `node_attempt` span with one child `tool_call` span for a built-in function (`script` for a Plugin function), carrying the function id.
- **App.** A function node shows a function mark and the word "Function" where an agent node shows an agent. The node title stays plain language; the registry id appears only in the node's details.

## Considered Options

- **Give agent nodes tools**: rejected. A node deliberately inherits no transcript or tool authority, so its effects stay unreachable and its prompt can claim nothing it did not do. Tools would give up that isolation for every node to serve a few.
- **Keep deterministic steps in the PM's conversation**: rejected. They are not nodes, so no criterion covers them, the Verifier cannot score them, and they cannot run in parallel or retry.
- **A `command` capability that runs a shell or script**: rejected for v1. It needs command admission and a confined exec domain, which the agent `command` tool already goes through (ADR 0006); it belongs behind a Plugin once the registry exists.
- **Read-only functions only**: rejected. The common case writes a Document (a collected list, a report), and Document versions make that write revertible.

## Consequences

- Schema v3 changes `WorkflowGraph` parsing, the JSON schema (`capability` is no longer a constant), the dispatcher and the Workflow trace; the Workflows screen gains the function mark.
- Function nodes are the first node kind with effects. The comment that agent nodes have no external-effect authority stays true for agent nodes only, and settlement and recovery gain a path that holds no tokens.
- The riskiest assumption is idempotence. `maxAttempts` retries and Workflow recovery rerun a node, and that is safe for atomic Library writes keyed by attempt. A future function with effects outside the Library must declare itself non-idempotent and run once.
- Write authority depends on the document versions proposed in ADR 0011, which do not exist yet. Until they do, functions are read-only.
- `GLOSSARY.md` gains **Function**. Nothing here is implemented yet: the schema, the registry and the executor branch do not exist.
