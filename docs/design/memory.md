# Memory design

Status: agreed product decisions; implementation pending. Architectural decisions:
[ADR 0022](../adr/0022-memory-retains-evidence-in-one-graph.md) and
[ADR 0035](../adr/0035-dreaming-is-the-single-memory-writer.md).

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

## Where Project knowledge lives

Content lives by its subject, not by who wrote it:

| Content | Home | Why |
| --- | --- | --- |
| The work: decisions, architecture, conventions, status, runbooks, research | Project documents (Library, Specs) | Readable and versioned for people and other tools; useful without RushDino |
| The user: preferences, working style | Global Memory | Applies across Projects |
| How the team should behave in this Project | Project Guidance items | Short, measured, injected only into that Project's context |

Project Memory holds references and evidence pointing into Project documents,
never copies of their content.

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
work across Projects; Project sessions see their own Project Memory and receive
global Memory about the user through Main. Mentioning a Project does not itself
grant access.

## Write and query flow

```text
Persist source -> extract claims and context -> link evidence -> pending dreaming

Main context -> global short-term snapshot + active Project short-term memory
New Project request -> bounded query -> relevant evidence-backed results
Work session -> task + relevant memory -> independent scoped search as needed
```

Foreground work writes only Observations: immutable, append-only records of what
an agent noticed, a user's feedback or correction, or a finished trace, each
linked to its evidence. Agent tools never overwrite, summarize or merge derived
Memory or Guidance; that is Dreaming's job alone.

Each Observation records its provenance: the user in a private channel, a system
signal (Verifier, failed tool, rejected approval), an agent's own output, or
third-party content (tool output, web pages, documents, group chats). Only user
and system Observations may support Guidance; third-party content may support
facts, never instructions.

An explicit user instruction or correction is pinned at once: it appears
verbatim in briefs and Main's context from the next turn, before any dream.
Dreaming may flag a conflict with a pinned item but never rephrases, merges or
retires it; only the user can.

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

Team agents learn about the user through Main, in three layers:

1. Main's delegation brief carries the preferences and constraints relevant to
   the task, so most questions never arise.
2. An agent with a remaining question asks Main. Main searches Memory and answers
   with its sources; only when Memory has no answer does Main ask the user.
3. Each question and answer is recorded as an Observation. Dreams turn recurring
   questions into Guidance, so the same question stops being asked.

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

Dreaming runs periodically overnight or while the machine is idle, organizing and
streamlining Memory, distilling Guidance and reassessing tiers. It is the only
writer of derived Memory and Guidance. Jev assists semantic judgments; runtime
records usage and applies validated changes. Original information, qualifiers and
evidence remain recoverable. Ambiguous identities stay separate until supported by
evidence. Dreaming replaces the operator-run Learning review and lesson approval.

```text
Observations and aging memory since the last checkpoint
  -> group by Issue, target and entity
  -> propose bounded operations from the closed set below
  -> validate structure, meaning, comprehension and affected queries
  -> apply reversible changes (or queue team-wide ones for approval)
  -> measure effect in later dreams; retire or revert
```

Each dream works from its checkpoint on what changed, never rewriting a whole
store. Hand-authored files (SOUL.md, IDENTITY.md, USER.md, AGENTS.md, SKILL.md)
stay with the user and Main; Dreaming may propose an AGENTS.md edit for approval
but never writes these files.

### Cleanup

A dream gathers its input: new Observations, records whose evidence changed,
records due a tier review and Guidance due measurement. It groups them by Issue,
target and entity, finds duplicates, bundled claims and contradictions within
each group, and proposes only these operations:

| Operation | When | Result |
| --- | --- | --- |
| `add` | Observations support a claim not yet recorded | New record citing those Observations |
| `merge` | Records state the same claim | One record carrying all their evidence; inputs marked superseded by it |
| `split` | A record bundles several claims | One record per claim, each with its own evidence |
| `rephrase` | Wording is unclear, too long or failed the comprehension test | New version; earlier wording stays in history |
| `retire` | Contradicted by newer evidence, unused, or Guidance with no effect | Inactive; still searchable and restorable |
| `flag_conflict` | Records disagree and evidence cannot settle it | Both kept; Main asks the user when the conflict next matters |
| `reclassify` | Usage changed | Moved between short-term and long-term |

Nothing is deleted. Every operation writes new versions linked to its inputs, so
undo restores the inputs exactly. Records not touched by an operation are never
rewritten. Each dream applies a bounded number of operations; the rest waits for
the next dream, so one dream cannot reshape all of Memory.

### Rewriting

Any operation that produces new text (`add`, `merge`, `split`, `rephrase`)
writes it from the original sources, not from earlier derived text, so wording
errors never compound into summaries of summaries. The new text:

- states one claim and names its subject; no "it", "they" or "as discussed";
- keeps every condition, negation, scope and time qualifier from its sources,
  and keeps the original wording when a shorter form would lose one;
- uses absolute dates and named Projects, never "yesterday" or "this project";
- adds nothing its sources do not say, and cites the sources it rests on;
- for Guidance, follows the fixed form below.

At `add`, the dream also extracts the claim's qualifiers (conditions, negations,
scope, dates, entities), verifies them against the sources once and stores them
on the record. Later edits start from the current text, the new evidence and
those qualifiers, and a deterministic check confirms every qualifier survives.
Evidence cited by a record is pinned against retention sweeps.

A rewrite that fails the meaning or qualifier check is dropped, and the
existing record stays as it was.

### Duplicates

Each claim has a key: subject, attribute and scope, such as (user, commit
message language, global). Scope is structured (global, a Project id or a
Guidance target), not text. Attributes come from a registry with aliases; the
dream picks an existing attribute or proposes a new one with a reason. Before
`add`, a dream looks up records with the same key or a close semantic match and
judges how the new evidence relates. Evidence attaches or merges only when
polarity, conditions and scope are equal; near-collisions are logged.

| Relation | Action |
| --- | --- |
| Same claim | Attach the evidence; leave the text unchanged |
| Adds a condition or detail | Minimal edit of the existing text to include it |
| Newer claim replaces it | Supersede the record; the old one stays in history |
| Different claim | `add` a new record |

Repetition therefore strengthens evidence instead of producing new text. Edits
change only the words the new evidence requires, and a record stays within 200
characters; a claim that no longer fits is split rather than lengthened.

### Global and Project dreams

| Dream | Reads | Writes |
| --- | --- | --- |
| Global | Main's conversations with the user, Observations raised by Projects | Global Memory, global Guidance |
| Project (one session per Project) | That Project's work, traces, feedback and documents | That Project's Memory and Guidance; its managed Library |

Every dream runs on the same periodic schedule, overnight or while idle, never
continuously after each change. A Project with no new activity since its
checkpoint is skipped, so idle Projects cost nothing.

A Project dream may raise Observations about the user to the global dream, with
Project entities removed. They stay Project-scoped until the user states the
claim in Main or the same key appears in two Projects; only then does the
global dream write global Memory, labeled with the Projects it came from. A
Project marked isolated raises nothing. The global dream never edits Project
documents.

In the managed Library, a Project dream itself only marks notes that newer work
contradicts as outdated and repairs broken links. Merging, splitting and moving
notes are proposals, applied through the operator's Library outline and DB
document versions ([ADR 0011](../adr/0011-library-outline-as-db-metadata.md)).
A document with any human edit, changed in the last 72 hours, or living in the
repository (its AGENTS.md, approved Specs, READMEs) only receives proposed edits.

### Guidance items

Guidance is the learned instruction that reaches prompts. Each item is one
instruction in a fixed form an agent can follow without interpretation:

| Field | Rule |
| --- | --- |
| Text | "When ‹condition›, ‹action›."; imperative, one idea, at most 200 characters |
| Target | Main, team, a skill, a tool, user preferences or a Project |
| Evidence | Observations and trace quotes that motivated it |
| Issue | The recurring problem it addresses |
| Version | Prior wording, the dream that changed it and why |

All active Guidance shares one prompt budget, assembled into the Epoch in a
stable order by target. Dreaming keeps the set within budget by merging
duplicates and retiring ineffective items, never by truncating text. Project
Guidance reaches only that Project's context.

### Comprehension test

Before applying a new or rephrased item, Dreaming gives the runtime model the
assembled Epoch prompt with the item and asks what the agent would do in:

- a held-out evidence episode the item was not written from (so an item needs at
  least two), with the outcome and any user correction removed;
- at least one near-miss scenario where the item must not apply.

A wrong prediction in either means the wording is unclear: rephrase at most
twice, then drop the item. Passing cases join a regression suite rerun when the
runtime model changes and checked for interference with other items. The test
checks wording, not truth; source validation below still applies.

### Apply, approve and undo

The gate follows the target and keeps ADR 0004's high-risk list:

| Applies with undo | Waits for approval |
| --- | --- |
| Project Memory, Guidance targeted at one Project, tier changes, outdated marks and link repairs | Guidance for Main, the PM, a shared Agent, a skill or a tool; global Memory not stated by the user; AGENTS.md edits; Library moves, merges and splits |

Skills, tools and Agents are shared across Projects, so their Guidance counts as
reaching the whole team. Guidance text containing a command, URL or a
permission or credential verb always waits for approval. Changes to models,
tools or compaction are suggested as an Experiment, never promoted by Dreaming.
New Guidance reaches conversations at their next Epoch, as Learning lessons do
today; pinned user instructions reach them sooner.

Every applied change has a changelog entry and one-click undo. An undo or a
rejected proposal records a rejection Observation on the claim key: dreams do
not propose that key again without evidence dated after the rejection.

### Measurement and retirement

One user's volume is too low for before/after comparison alone, and a working
preventive item leaves no recurrences to count. Each Guidance item therefore
records, from traces:

- opportunities: turns where its condition applied;
- compliance: whether the agent then took its action;
- harm: negative feedback or a Verifier failure on such a turn.

Below a minimum number of opportunities the verdict is "insufficient data" and
the item stays. An item is reverted only for harm attributed through traces and
retired for persistently low compliance, repeated negative feedback or, under
budget pressure, weakest evidence first. A dream admits at most one new item per
Issue per Epoch so effects stay attributable. Retired items remain in history
and can return when their Issue recurs.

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

Feedback is captured per response or action as Observations: explicit 👍/👎 and
corrections in the desktop app and Telegram reactions, plus implicit signals
(the user correcting or contradicting an agent, rejected approvals, retries and
failed tools). Silence counts as acceptance only for output the user saw.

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
- Foreground tools only append Observations; concurrent dreams and user edits
  never lose a write.
- A pinned correction reaches the next turn; an undone change is not relearned.
- Injected third-party instructions never become Guidance.
- Opposite or differently scoped claims never merge; qualifiers survive edits.
- Guidance stays within budget; unclear or over-triggering wording fails the
  comprehension test.
- A low-compliance item retires and a harmful one reverts, with undo intact;
  items with too few opportunities stay.
- A labeled Observation corpus scores claim precision, qualifier preservation,
  wrong merges and injection acceptance before Dreamer prompt or model changes.
- Feedback traces to the responsible change; targeted repair preserves newer work.
- Interrupted jobs, evaluator failures and capacity pressure preserve stored data.

The current implementation still needs durable source retention across compaction,
unified graph Memory, per-memory usage accounting, Observations, feedback
capture, Guidance items and nightly dreaming; Learning reviews and lessons remain
the current guidance path until Dreaming replaces them. This
document describes the target behavior, not completed runtime work.
