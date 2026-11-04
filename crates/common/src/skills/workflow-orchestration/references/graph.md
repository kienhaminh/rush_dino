# Authoring a Workflow graph

Read this when writing or revising a Workflow definition. Every rule here is checked
at admission, so a graph that breaks one is refused.

## Definition

A definition is JSON: `name`, `purpose`, `mode` (`fixed` or `adaptive`), `instructions`,
`completionCriteria`, `enabled`, `maxNodes`, `validator` and, for `fixed`, a graph.
Write it to a file and run `rushdino workflow create --file <path>` or
`rushdino workflow update <id> --file <path>`. Only Main may write one (others get
`operator_only`); each change is a draft version the operator approves in the app.

`name` is the reusable outcome as a short action and its object, in the user's
language: 3–8 words, at most 60 characters (`Tiếp nhận và xử lý bug`,
`Review patch and test evidence`). `instructions` carry how the work runs: stages,
sources, constraints. Observable completion conditions go in criteria.

## Graph

A graph has `schemaVersion: 4`, `objective`, `criteria`, `maxConcurrency`, `nodes`,
`edges` and a whole-workflow `validator: {source, criteria}` listing every graph
criterion. Versions 2 and 3 are retired and refused with `graph_schema_retired`.

- **Nodes** are meaningful stages. Each has a stable unique `id`, `capability: "script"`,
  `instructions`, `dependsOn`, `inputs: []`, `outputs: []`, `arguments`, `inputSchema`,
  `outputSchema`, `script: {source}`, `validator: {source, criteria}`,
  `timeoutSeconds` and `maxAttempts`. Give each node the context and constraints it needs.
- **Edges** carry dataflow: `from`, `to` and `mappings` of `fromPointer`/`toPointer`
  JSON Pointers from producer output to consumer input; mappings overlay static
  `arguments`. `dependsOn` lists exactly the incoming edges' nodes, and the graph is
  acyclic. Independent nodes run concurrently up to a modest `maxConcurrency`.
- **Schemas** require `type` and support `properties`, `required`, `items`,
  `additionalProperties`, `enum`, `const`, `minimum`, `maximum`, and min/max length,
  item and property counts; `$ref`, `oneOf` and `pattern` are refused. A node's output
  must match its `outputSchema`, and a failed validation stops downstream nodes.

```json
{
  "schemaVersion": 4,
  "objective": "Count open TODO markers",
  "criteria": ["The report states how many TODO markers were found"],
  "maxConcurrency": 1,
  "nodes": [
    {
      "id": "scan",
      "capability": "script",
      "instructions": "List TODO markers in the supplied notes.",
      "dependsOn": [],
      "inputs": [],
      "outputs": [],
      "arguments": {"notes": "TODO: add tests\nTODO: update docs"},
      "inputSchema": {"type": "object", "properties": {"notes": {"type": "string"}}, "required": ["notes"], "additionalProperties": false},
      "outputSchema": {"type": "object", "properties": {"markers": {"type": "array", "items": {"type": "string"}}}, "required": ["markers"], "additionalProperties": false},
      "script": {"source": "return {markers: input.notes.split('\\n').filter(line => line.startsWith('TODO'))};"},
      "validator": {
        "source": "const out = input.inputs.outputs.scan; const ok = out.includes('TODO'); return {passed: ok, summary: ok ? 'markers listed' : 'no markers', criteria: input.criteria.map(criterion => ({criterion, passed: ok, evidence: ok ? [{nodeId: 'scan', quote: 'TODO'}] : []}))};",
        "criteria": ["Every listed marker starts with TODO"]
      },
      "timeoutSeconds": 60,
      "maxAttempts": 2
    },
    {
      "id": "report",
      "capability": "script",
      "instructions": "Report the number of markers.",
      "dependsOn": ["scan"],
      "inputs": [],
      "outputs": [],
      "arguments": {},
      "inputSchema": {"type": "object", "properties": {"markers": {"type": "array", "items": {"type": "string"}}}, "required": ["markers"], "additionalProperties": false},
      "outputSchema": {"type": "object", "properties": {"summary": {"type": "string"}}, "required": ["summary"], "additionalProperties": false},
      "script": {"source": "return {summary: `Found ${input.markers.length} TODO markers`};"},
      "validator": {
        "source": "const out = input.inputs.outputs.report; const ok = out.includes('TODO markers'); return {passed: ok, summary: ok ? 'count reported' : 'count missing', criteria: input.criteria.map(criterion => ({criterion, passed: ok, evidence: ok ? [{nodeId: 'report', quote: 'TODO markers'}] : []}))};",
        "criteria": ["The summary states the marker count"]
      },
      "timeoutSeconds": 60,
      "maxAttempts": 2
    }
  ],
  "edges": [{"from": "scan", "to": "report", "mappings": [{"fromPointer": "/markers", "toPointer": "/markers"}]}],
  "validator": {
    "source": "const out = input.inputs.outputs.report; const ok = out.includes('Found'); return {passed: ok, summary: ok ? 'report ready' : 'report missing', criteria: input.criteria.map(criterion => ({criterion, passed: ok, evidence: ok ? [{nodeId: 'report', quote: 'Found'}] : []}))};",
    "criteria": ["The report states how many TODO markers were found"]
  }
}
```


## Scripts

Scripts read `input`, call `rd.call(command, arguments)`, may `rd.emit`, and `return`
JSON. Trusted context, including the original Task, is in `rd.context.workflow`. All
real work goes through commands, and a script reports only checks a command ran:

- `agent.run {prompt, workspaceId | environmentId, cwd?, timeoutSecs?, agent?, modelTier?}`
  hands one task to RushDino's agent, which reads, edits and runs checks inside that
  folder. `agent` names the teammate whose prompt it uses (Ankylo, the coder, by
  default). `modelTier` is `fast` by default, `balanced` for ordinary work needing
  more capability, `deep` for complex reasoning or coding; it resolves on the Workflow
  provider, and omitting it keeps the Workflow's pinned model.
- `exec.process` runs programs in the bound Project.
- `environment.create` makes a runnable environment of the Project: a worktree and
  branch running the services of `.rushdino/environment.toml`, with its own database
  copy when it declares `[data]`. `environment.get`, `environment.probe` (HTTP to its
  primary service; `stale` when commits landed after start) and `environment.release`
  take its `environmentId`, as does `agent.run` in place of `workspaceId`.

Scripts hold work and evidence only; actor, conversation and database state stay
with the runtime. An adaptive script may return
`continuation: {graph: <schemaVersion 4 graph>, reason: string}` to add a batch.

## Validators

A validator returns `{passed, summary, criteria: [{criterion, passed, evidence: [{nodeId, quote}]}]}`
with every supplied criterion. Each quote is an exact nonempty substring of the
serialized candidate in `input.inputs.outputs`; for repository work, quote the
evidence `agent.run` or `exec.process` returned. Node validators also receive
`input.value` and the node's original input. Whole validators see earlier validated
batches as `batch0_nodeId` and current outputs by node ID; the approved final
validator stays authoritative as adaptive batches change. Validators may get and
probe environments, never create or release them.

## Binding a Spec

In a Project, a Workflow that delivers any criterion of an approved Spec binds it.
List each Spec under the graph's `specs` as `{"slug": "login", "revision": 2, "outOfScope": ["AC-3"]}`
with the approved revision, and give each node the criteria it delivers in `covers`
(`["login#AC-1"]`). Every criterion of a bound revision is covered by a node or listed
in `outOfScope`; admission refuses a stale revision or an uncovered criterion. Bound
criteria do not reach the Workflow validator by themselves, so put the ones the run
must prove in `graph.criteria`. A request that changes a Spec's goal, scope or
criteria needs a new approved revision first; the `spec-verification` skill covers
refusals and drift.
