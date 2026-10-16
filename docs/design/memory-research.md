# Memory implementation research

Research by a gpt-6-astra subagent at high reasoning, 2026-10-06.
Recommendations supplement [Memory design](memory.md); they are not approved
requirements or measured optimal settings. No runtime changes or benchmarks were
performed during this research.

## Recommended baseline

| Concern | Recommendation | Tradeoff |
| --- | --- | --- |
| Activity | Count distinct days with attributable use in a rolling window | Easier to explain than decay; window boundaries need evaluation |
| Attribution | Runtime records retrieval; verified output/action links count as use; ambiguous self-reports stay pending | Conservative counts miss some silent uses but avoid fabricated usage |
| Search | Existing SQLite FTS5, scoped candidates, small Jev rerank, lexical fallback | Add semantic indexes only if measured recall requires them |
| Context | Existing Epoch snapshot manifest plus bounded on-demand results | User confirmed a small top-K recent global snapshot with a token cap |
| Dreaming | One resumable worker; tier changes and reversible links/grouping first | Defer generative rewriting until its benefit and cost are demonstrated |
| Documents | Managed Git per Project; append-only evidence history, incremental local index | Must reconcile Git and database writes after crashes |

## Starting values to evaluate

These values are experimental, not conclusions about optimal behavior:

- Activity: distinct UTC days used in 28 days; new-memory grace of 7 days.
  Move to long-term after 14 unused days and fewer than 3 used days in the window.
  Attributable renewed use can reactivate memory; dreaming rewrites never reset age.
- Snapshot: at most the smaller of 4,000 tokens and 5% of usable context;
  approximately 40% global and 60% active Project, borrowing unused allocation.
- Additional search: 2,000 tokens subject to a cumulative turn budget;
  up to 32 candidates and a 2-second total reranking deadline with lexical fallback.
- Dreaming: due at 03:00 local time, run after 10 idle minutes; one catch-up run
  when available. Do not wake the machine or introduce an unrequested daemon.
  Start with one worker, 5 minutes, 32 candidates, at most 8 semantic changes,
  100,000 Jev input tokens and 16 HTTP attempts including retries, stopping at the
  first limit. Persist remaining work and allocate fairly across Projects.

Tier eligibility never forces every eligible memory into a snapshot or excludes
long-term memory from search. The user confirmed that global context needs only a small top-K snapshot of
recent information. The exact K and token cap remain tunable; selection does not
require every global short-term record to appear.

## Observable use

Record the exact version retrieved and the answer/action that demonstrably used
it. Agent-declared IDs alone are reports, not proof. A matching preference in an
answer also does not prove causal use. Retain uncertain candidates for bounded
background assessment; do not call a new evaluator on every turn. Keep attribution
precision, recall and coverage separate. Retries share a logical operation id.

## Dreaming and fault attribution

Code generates bounded candidates; Jev judges identity, support and qualifiers.
Its current client supports judgments/ranking rather than arbitrary rewritten
summaries. A future generative rewrite needs a separate model call and budget.
Keep original claims and sources, with reversible aliases or links. Validate
structure, source-backed meaning and affected queries before applying. Separate
judge passes may share errors and are not proof.

A repair must identify a localized, reproducible, source-backed failure. Apply an
inverse change with revision/dependency checks, not a database restore. Preserve
newer unrelated writes. Keep minimal durable lineage beyond ordinary trace/Epoch
retention, so future feedback can still identify the responsible transformation.

## Git and index consistency

Capture imported/managed Documents and external versions before returning their
content or snippets to an agent. The indexed, hashed, captured and returned bytes
must agree. Revalidate stale index results. Retain original uploads and extracted
text with parser identity when the extraction supplies evidence.

Use a reachable append-only evidence branch; a commit hash stored only in SQLite
does not prevent Git garbage collection. Record a durable capture intent, create
objects, update the ref conditionally, finalize the database reference, then
publish the result. Reconcile interrupted intents after restart. Avoid file or
network I/O inside SQLite write transactions.

Reuse Library indexing and refresh only relevant Projects. Start with dirty
queues and idle polling rather than requiring a complex watcher subsystem.

## Implementation risks found

The subagent reported these locations in the inspected working tree; line numbers
may change. Confirm them before implementation:

- `crates/agent/src/conversation_completion.rs:89` and `conversation.rs:345`:
  compaction/reset paths can delete original messages.
- `crates/knowledge-graph/src/service.rs:76`: source hash is recorded before
  extraction succeeds, potentially preventing same-content retries.
- `crates/knowledge-graph/src/repository.rs:332`: support count is ingestion,
  not usage; `:222` filters short query words and warrants Vietnamese fixtures.
- `crates/common/migrations/20261005151816_project_library.sql:1`: global
  name-based entity identity, mutable source version and Project cascades need
  review against durable scoped history.
- `crates/agent/src/library/mod.rs:98` and `library/index.rs:84`: existing
  FTS5/refresh provides a foundation; cross-Project refresh costs need bounding.
- `crates/common/src/jev.rs:9`: current judgment client limits and timeout need
  an overall operation budget rather than only per-request timeouts.
- `crates/agent/src/tools/conversation_history.rs:88` versus
  `crates/server/src/knowledge_graph_bridge.rs:22`: preserve source audience ACLs
  in derived memory; global scope does not mean disclosure to every channel.
- `crates/agent/src/tracing/retention.rs:29` and `epoch/retention.rs:94`:
  memory provenance cannot depend solely on expiring trace records.

Enforce Main-only persona editing in runtime admission. Legacy snippets with
missing sources must stay labeled as missing evidence, not receive invented
provenance. Removing a Project from the UI must not accidentally cascade history.

## Evaluation before rollout

Extend existing lifecycle, brain, Jev-memory and Project Library proofs according
to `docs/testing.md`; avoid duplicate scenarios. Require repeatable artifacts for:

1. Original message IDs/content survive compaction, reset and restart.
2. Published Document evidence survives edits, deletion, Git GC and interrupted
   capture with exact hash recovery.
3. Extraction retries succeed without multiplying evidence or usage.
4. Project/channel isolation and same-name entities remain distinct.
5. Current/historical queries preserve negation, context and time in Vietnamese
   and English within budget.
6. Retrieval-only events never increase activity; verified use counts once;
   uncertain silent use remains explicit.
7. Deliberate dreaming regressions are rejected; targeted repair preserves
   concurrent unrelated edits.
8. Offline evaluators, sleep, restart and full storage preserve data and budgets.

Evaluate semantic attribution in shadow mode against human-labeled examples.
Measure retrieval regressions, coverage, tokens, requests, cost, p95 latency and
write-lock waits. Do not use an average evaluator score as the only acceptance gate.

## External sources

- [SQLite FTS5](https://www.sqlite.org/fts5.html): BM25 and tokenizer behavior.
- [SQLite transactions](https://www.sqlite.org/lang_transaction.html): concurrent
  writers and transaction constraints.
- [Git garbage collection](https://git-scm.com/docs/git-gc): reachable history.
- [Git update-ref](https://git-scm.com/docs/git-update-ref): conditional ref updates.
- [TypeSafe model documentation](https://docs.typesafe.ai/models): model interfaces,
  pricing and language evaluation. Recheck actual model/version and pricing when
  budgeting; no end-to-end savings have been measured.
- [Turpin et al.](https://arxiv.org/abs/2305.04388): limits of model self-explanations;
  this is supporting caution, not a direct evaluation of RushDino memory usage.
