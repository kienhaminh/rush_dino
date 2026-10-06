# Memory design

Status: agreed product decisions; implementation pending. Architectural decision:
[ADR 0022](../adr/0022-memory-retains-evidence-in-one-graph.md).

## Purpose and ownership

Memory connects present work with past user conversations, feedback, Documents
and decisions. One knowledge graph preserves those relationships, their context,
changes over time and evidence. Short-term and long-term are classifications
within that graph; neither implies truth or authority.

Only Main may proactively edit SOUL.md and IDENTITY.md. Dreaming and work sessions
cannot. When a user instruction conflicts with a Project source, the agent asks
the user to resolve the conflict before performing the conflicting work, then
records and follows the confirmed direction.

## Sources and Document discovery

| Data | Durable source | Graph reference |
| --- | --- | --- |
| Main and channel messages, feedback | Full local history | Stable message/feedback id and relevant passage |
| Documents | RushDino-managed Git history | Repository, commit, path, content hash and relevant span |
| Derived Knowledge | Versioned graph records | Supporting sources and derivation links |

Compaction reduces only the context sent to the model API. Original messages
remain fully visible and retrievable locally.
Main has one continuing conversation without message deletion; channel messages
also retain their local copies.

Each Project automatically indexes supported Documents in its attached folders,
respecting exclusion rules and user-selected exclusions. Changes update the local
index incrementally. Agents search and read relevant sections; indexing does not
load all Documents into context or turn every passage into Memory. Build on the
existing Project Library search.

Imported and externally used Document versions, including uncommitted content,
are captured in managed Git without committing to user working repositories.
Referenced revisions must remain reachable. Memory does not duplicate full
Document history; an unavailable source is reported as unavailable rather than
substituted with the current file.

## Context, time and evidence

The graph connects entities, interactions, claims, context and sources:

```text
User interaction / Document
           |
       source evidence
           |
    claim or decision ---- applies in ---- Project / user-agent context
           |
    corrects / supersedes
           |
     earlier version
```

Context means the user and agent environment: Projects, interactions, feedback
and working conditions. Preserve changes to these relationships, not just their
latest state. Feedback links to the response or action it evaluates.

Distinguish when something happened, when a claim applied, when it was recorded,
when it was used and when independent evidence confirmed it. Unknown times remain
unknown. Corrections retain earlier interpretations and their evidence so queries
can recover both past decisions and current understanding.

Access scope is enforced during search, traversal and evidence reads. Main can
work across Projects; Project sessions see their own and permitted global Memory.
Mentioning a Project does not itself grant access.

## Write and query flow

```text
Persist source -> extract claims and context -> link evidence -> pending dreaming

Main context -> global short-term snapshot + active Project short-term memory
New Project request -> bounded query -> relevant evidence-backed results
Work session -> task + relevant memory -> independent scoped search as needed
```

Save sources before extraction; failed extraction remains retryable. Reprocessing
the same source must not multiply evidence or usage. Explicit corrections become
available to queries immediately.

A small snapshot of recent global short-term memory is always included: select
top-K recent items within a token budget, not every global short-term record.
The exact K and token cap are tunable implementation defaults. Unselected items
remain searchable; snapshot selection does not change their memory tier.
Project memory is included only for
the active Project or when requested or mentioned, including cross-Project synthesis.
Main primarily delegates work to sessions, receives results and reports to the user.

Snapshots remain stable until compaction/reset. New instructions already appear
in the current conversation. When another Project is mentioned or requested,
query only what the task needs within a context budget; do not append its entire
snapshot. Main passes relevant memory and constraints to work sessions, which may
retrieve additional evidence within their authorized scope.

Agents search when the current context lacks needed history, preferences,
decisions, explanations or evidence. Search covers both memory tiers and returns
claims with their Project/time qualifiers, uncertainty and source references.
Historical queries can return superseded claims; current answers distinguish
them from applicable claims. Relevance and evidence determine retrieval priority,
not frequency of use alone.

## Usage and memory tiers

| Signal | Meaning |
| --- | --- |
| Retrieved | Selected or placed in context |
| Used | Contributed to an answer, decision or action, including silently following a preference |
| Confirmed | Supported by new independent evidence |

Only attributable use contributes to activity. Link it to the memory version and
answer/task step; if contribution cannot be established, record retrieval only.
Retries, repeated injection and dreaming reads must not inflate usage.

New and actively used memory belongs in short-term. Infrequently used memory
moves to long-term and remains searchable with its history and evidence. Renewed
use can return it to short-term. Activity depends on actual usage frequency and
recency; it is separate from evidence strength and query relevance.

There is no automatic deletion or expiry. Tier changes reduce active context and
processing, not retained storage. Numeric scores and transition thresholds will
be calibrated against observed behavior rather than fixed by this design.

## Nightly dreaming

Dreaming runs periodically overnight in the background, organizing and streamlining Memory
and reassessing tiers. Jev assists semantic judgments; runtime records usage and
applies validated changes. Original information, qualifiers and evidence remain
recoverable. Ambiguous identities stay separate until supported by evidence.

```text
Select changed or aging memory
  -> propose organization and tier changes
  -> validate structure, meaning and affected queries
  -> apply reversible changes
  -> retain trace for later evaluation
```

Validation precedes application:

- Check evidence reachability, lineage, Project scope and time qualifiers.
- Evaluate meaning in a separate pass against original sources, including
  subjects, negations and conditions. A second model judgment is not proof.
- Compare affected queries before/after against source-backed expectations;
  detect lost retrieval paths as well as changed meaning.

Changes must not overwrite concurrent foreground edits. Interrupted work must be
resumable without duplicate effects. If semantic evaluation is unavailable, defer
those changes and preserve existing memory. Scheduling and resource budgets are
implementation parameters.

Dreaming, evaluation and repair are silent. Logs retain change ids, before/after
versions, evidence, model/policy versions, check results and costs. Answer and
retrieval traces identify the memory versions used.

### Feedback and repair

A user correction starts an investigation. Trace it through the answer, query,
memory version and dreaming change to the source. Distinguish a new decision from
an earlier error, and distinguish extraction, organization, retrieval and answer
generation failures.

Automatically reverse only a localized, reproducible error confirmed by evidence.
Uncertain judgments remain suspicions; use source-backed records while the derived
interpretation is disputed. Reverse the implicated change, re-evaluate dependent
results and rerun its checks without overwriting later unrelated work. Log the
cause, evidence, repair and outcome. These checks cannot guarantee detection of
every semantic error.

## Capacity and verification

Retained history grows. When storage cannot accept writes, report the failure,
pause intake and write-requiring dreaming, and keep existing data readable. Never
claim a failed write succeeded or automatically delete history to make room.
Storage failures are operational errors, distinct from silent dreaming logs.

Implementation must demonstrate these behaviors with repeatable E2E artifacts:

- Compaction preserves full local history; Document edits preserve Git evidence.
- Scoped, time-aware queries retrieve old and current claims from both tiers.
- Real use drives tier changes; retrieval and retries do not inflate it.
- Dreaming preserves information and detects source-backed query regressions.
- Feedback traces to the responsible change; targeted repair preserves newer work.
- Interrupted jobs, evaluator failures and capacity pressure preserve stored data.

The current implementation still needs durable source retention across compaction,
unified graph Memory, per-memory usage accounting and nightly dreaming. This
document describes the target behavior, not completed runtime work.
