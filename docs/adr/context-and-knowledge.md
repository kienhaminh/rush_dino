# Prompt context, Specs, Library and skills

A conversation's system prompt is an Epoch snapshot, refreshed at compaction, context reset, or an idle/Dreaming maintenance boundary for user conversations (Pinned instructions are the one exception), so the prefix stays cache-stable and a running turn never sees its instructions change. Its Project context is Project instructions plus approved Spec criteria; nothing else from the Library is injected. Specs change only through operator-approved immutable revisions and bind Workflows and Verifier scoring. Other Documents are found on demand through per-Project full-text search that is never stale. Skills are discovered live, and a skill selected for a run is frozen with that run.

## Prompts are Epoch snapshots refreshed at owner-controlled boundaries (ADR 0005, ADR 0023)

- A conversation captures its system prompt when its context starts and keeps it across turns and server restarts.
- Changes to instruction files, user preferences, skill and agent indexes, Project context, Dreamer Guidance items and Pinned instructions remain pending until compaction, context reset or automatic idle/Dreaming maintenance. The next turn uses the refreshed prompt; the current turn keeps its original one. Failed compaction keeps the existing prompt. In Project prompts, the Project's Guidance replaces Main's.
- Local user conversations automatically take pending prompt changes after operator inactivity (`prompt.pending_epoch_idle_minutes`, default five minutes; scan once a minute), and after a completed or skipped dream. A new server observes its own inactivity window before idle refresh. Active or waiting work, pending messages and unfinished Task Plans defer the switch. Agent-owned and frozen Workflow bindings stay with their execution owner. The runtime holds the conversation lane and rechecks eligibility in the transaction publishing the new binding; unchanged digests do not create another history entry. Stored messages and earlier trace Epochs stay intact.
- Automatic refresh resolves the current engine under the runtime's reload lock, including when an older engine started the dream. A reload cannot replace that engine while it builds and publishes the snapshot. Required context-store read failures defer refresh rather than persisting missing instructions; the next successful check retries.
- There is no product Apply now control. `POST /api/conversations/:id/refresh-prompt` remains an authenticated tooling endpoint, with owned-conversation admission and an atomic outcome/Epoch response. `GET` with `?pending=true` compares digests, caching only positive results for at most five seconds. Refresh invalidates cached results even when unchanged; a computation crossing an invalidation cannot repopulate the cache. Negative results are recomputed so new prompt inputs are detected without relying on write-path invalidation.
- The operator can also compact a session from the Context panel before the automatic threshold. Manual compaction summarizes the context the selected model would receive, keeps the latest exchange and the configured share of current history, and leaves the stored transcript intact. A running or queued turn blocks the operation; incoming turns wait until its summary, cursor and refreshed Epoch are saved together.
- Settings → General also owns running-turn compaction and the retained recent-context share. Running compaction defaults to strictly above 85% of the model context budget, retaining recent exchanges within 40% of that budget; idle/manual compaction uses the same retention ratio against current history capped by the model budget, always keeping the latest exchange. Retention must be positive, at most 95% and below the running threshold, which must be below 100%, to leave space for a summary and new work. Saving these ratios rebuilds the execution engine for subsequent turns and idle checks; interactive turns already in progress keep their original engine and settings. The idle enable switch governs only idle maintenance.
- Settings → General owns the system-wide idle compaction policy: enabled state, inactivity (1–10,080 minutes) and optional context threshold (0–99%, with zero disabling the occupancy gate). Defaults are enabled, 45 minutes and no minimum occupancy, so reusable idle contexts shrink even when usage is low. The root `auto_compaction` configuration takes precedence; an older `telegram.auto_compaction` value is imported only when no global section is supplied, and the next save writes the canonical global section. Changes apply at the next automatic check without restarting; admitted compactions keep their settings.
- Idle maintenance considers persisted reusable model contexts across local Main, Project, agent/cron and channel sessions. Single-use Workflow attempts and inbox task transcripts are execution evidence, not reusable idle contexts; their active loops retain their normal compaction and frozen recovery contracts. It uses the latest measured model window, including successful primary-call trace measurements for owners without usage rollups, and resolves that model against its execution profile. The recorded execution profile takes priority, followed by the operator's selected matching provider; absent both, only a single unambiguous matching profile is used. Maintenance never chooses arbitrarily between accounts or endpoints. Missing measurements or an unavailable matching provider postpone maintenance. One-shot sessions with no older exchange have nothing to compact. The server scans once a minute.
- Nonterminal runs, pending inbox messages and unprocessed Telegram receipts block idle maintenance. Reusable context owners and maintenance share a runtime-owned context lock across engine reloads; lossy trace status is never an execution lock. The runtime rechecks eligibility transactionally before publishing the summary and cursor; a new incoming message prevents a stale summary from being published. Interactive chats refresh their Operator Epoch at this boundary. Project/agent-owned Epochs remain bound to their owner's snapshot; maintenance never replaces them with a generic Operator prompt. Their execution owners retain control of prompt refresh and recovery. Stored transcripts stay intact, including Workflow replay evidence.
- Successful manual and idle compactions and context resets consume older measurements durably across restarts. The Context panel waits for the next measured reply instead of showing pre-compaction occupancy as current.
- No per-turn contract check rebinds a bound prompt: when RushDino's own prompt text changes, a user conversation takes it up at its next compaction, reset or idle/Dreaming maintenance boundary (ADR 0042).
- Exception: Pinned instructions (ADR 0035) reach the current Main conversation at once as a context message outside the cache-stable prefix, and the Epoch at its next refresh.
- Starting a conversation, resetting its context or switching its provider or model loads the current files. Main loads `AGENTS.md` (or the onboarding `BOOTSTRAP.md`), `SOUL.md`, `IDENTITY.md` and `USER.md`.
- `MEMORY.md` and daily notes are read from their current contents through memory tools, independently of prompt refresh.
- Snapshots serve tracing, Dreaming evidence, Experiments and Workflow runs; they do not model provider cache lifetime. The operator can see when the current prompt differs from the bound snapshot, with pending changes waiting for the boundary. Contents and ordering are deterministic so the prefix is identical between turns.

Why: stable contents preserve the cached system prefix between turns. Automatic maintenance adopts pending instructions without an operator remembering to apply them, while active work keeps its admitted snapshot. Provider cache policies can still affect reuse independently.

## Knowledge is Documents and facts, in layers; Library is folded in (ADR 0052)

- Knowledge is one object with two kinds: Documents (a Project's managed and linked files, sources of truth) and facts (relations the knowledge graph derives, which may be stale). A Document wins over a fact. Library is no longer a separate concept.
- It is layered like Memory: a Project layer per Project and a global layer. Documents always belong to a Project, so the global layer holds facts only.
- `rushdino knowledge search` returns both kinds, labelled: inside a Project, its `project` layer and `global`; outside any Project, `projects` (one layer per Project that matches) and `global`; with a precedence note. An agent inside a Project cannot name another. A Telegram group cannot search Knowledge (ADR 0050).
- The recall hint takes its Knowledge item from a Document, else from a fact.

Why: "document is also knowledge"; a separate Library name made agents treat the knowledge graph as the only Knowledge and left facts with no CLI, while Documents and facts answer the same question about the work. Accepted cost: code, API and UI keep the Library name until renamed.

## Memory and Knowledge load passively, with a recall hint (ADR 0051)

- Nothing from Memory, the knowledge graph or a Library is imported into a turn up front. Identity files (`AGENTS.md`, `SOUL.md`, `IDENTITY.md`, `USER.md`) and a Project's instructions and approved Spec criteria stay in the prompt: they are standing instructions, not recall.
- Right after the user's message, a cheap lexical pass (no model call, no folder rescan, the Document index as it stands) looks in the turn's scope for the one most related Memory item (a distilled record, else a memory-file line) and the one most related piece of Knowledge (a Document, else a fact). Only one that shares at least two of the message's significant words counts.
- When something counts, a short recall hint (each item cut to 160 characters, with its layer, where it lives and the `rushdino memory search` / `read` / `rushdino knowledge search` command to follow) goes at the tail of the context, just before the user's message, which stays last so the model answers the user. The hint is ephemeral: it is never saved and never reaches a later turn. The agent searches and reads further itself if the request needs it.
- A Telegram group gets no hint (ADR 0050).

Why: importing the top Memory snippets and graph facts on every turn spent tokens on material most turns never used, and presented it as if read and confirmed. A pointer costs a few dozen tokens, keeps the agent aware of what exists, and leaves the reading, and the judgment of what applies, to the agent. Rejected: a model call to pick or summarize candidates (latency and cost on every message). Accepted costs: lexical matching misses paraphrases, and an edit not yet indexed is not hinted until the next full Library search.

## Project context is Project instructions plus approved Spec criteria (ADR 0023, ADR 0005, ADR 0008)

- A Project Epoch's Project context is composed from the Project instructions and the approved Spec criteria plus changed sections. It is captured when the Epoch is created and refreshed at its owner's compaction, context reset or idle/Dreaming maintenance for a user conversation. The running turn keeps the context of its bound Epoch, so editing Project instructions or approving a new Spec revision affects only later boundaries.
- Project instructions include the root `AGENTS.md` (fallback `agents.md`) of the workspace and each linked folder, deduplicated and scoped per root. These instruction sources are operator-selected and separate from ordinary Library Documents. Loading is confined, UTF-8 only and bounded (32 KiB per file, 64 KiB combined), never partial. Nested instruction files remain task-scoped reads.
- Library Documents are never injected through manual or automatic pin state. The Project has no Library pin list, pin controls or pinned-document budget. The Glossary is an ordinary searchable Library Document, not specially injected. The full Spec text stays available through the Library.
- New Project Workflow runs capture the same context at Start; their agent and agent-session nodes receive it from the frozen Epoch. Workflow revisions and their provider and model bindings stay fixed per run, independent of the Project context snapshot.
- A bound historical Epoch is never rewritten, including any pin text it captured, so evidence resolves against exactly what the work saw; upgrades happen only at a new boundary, and recovered durable jobs keep their snapshot.

Why: pinning made ordinary Library files a separate prompt control with its own budget and UI; agents search for other Documents instead. This replaces the pinning clauses of ADRs 0005 and 0008 and the Project pin references in ADRs 0010 and 0011; Spec approval and Workflow binding are unchanged.

## Specs are living Documents changed through approved revisions (ADR 0008)

- A Spec describes one feature or area of a Project (for non-code Projects, a recurring deliverable or standing question) and lives as long as that area does.
- A draft is edited in place. Once the operator approves it, it becomes an immutable revision; every later change is a new revision that needs approval again. A Spec has at most one open revision (draft or submitted), based on the approved revision current when it opened, so revisions form a single line and nothing is rebased. Approval refuses a revision whose base is not the current revision.
- A request that alters an approved Spec's goal, scope or acceptance criteria becomes a new revision and waits for approval before execution: the diff is the proposal, approval the gate, its criteria the Verifier's. Implementation-only changes need no revision. The PM decides whether an uncovered area gets a Spec; the operator can require one.
- The DB owns approval. Spec text is Markdown in the Library's managed folder, read and searched like any Document. Status, revision number, approver and content hash live in the DB. Writes to an approved revision's file are refused, and a hash mismatch from an outside edit is detected.
- A Spec has Goal, Scope / Non-goals, and Acceptance criteria with stable ids (`AC-1`, ...), plus optional Context and Open questions. A draft with open questions cannot be submitted.
- A Workflow declares the current approved revisions it implements; Spec binding requires a Project context. It is admitted only if every criterion is covered by a node or explicitly marked out of scope for that Run. A Run keeps the revision it was admitted on. A scheduled run rebinds its copied Workflow to the current approved revisions and fails admission when a bound Spec has no approved revision or a criterion is now uncovered; the fix is revising the source Workflow.
- Direct delegations bind no Spec and are not verified against one; work that must satisfy a Spec goes through a Workflow. The Verifier scores each criterion, and output that departs from an approved revision without a new revision raises a Spec drift Issue.
- Only the operator retires a Spec; agents can only ask. Retiring is refused while a revision awaits approval, rejects an open draft, and is reversible. A retired Spec keeps its history and stays read-only, leaves new Project context and new Workflow bindings, and a running Run keeps its revision.

Why: agents miss constraints they were never shown and drift from the request, so each Project needs a binding statement that outlives the request. Rejected: one Spec per request (closed Specs stop binding, pile up and contradict each other); OpenSpec-style deltas (revisions already are the proposal and gate); editing approved Specs in place (Runs scored against criteria they never saw, approval record lost); approval in frontmatter (an agent could approve its own Spec).

## Library search is per-Project FTS5, reindexed at query time (ADR 0009)

- Each Project's Library is indexed with SQLite FTS5 (BM25) over the managed folder and the text and code files in linked folders. Jev re-ranks results when available; otherwise the order is BM25 alone. Library-scoped `grep` and `read` remain the fallback.
- Before returning results, search checks each indexed file for changes and reindexes what changed, so results never come from a stale index and no background watcher runs. Main's search walks the roots of every visible Project, so its latency grows with all Projects.
- Coverage is deliberately incomplete: only known text and code extensions are indexed, git-ignored files are not, very large roots are indexed only up to a file count with a warning, and large files are skipped, so their content is unsearchable.
- No query syntax reaches the index: terms are matched for high recall, and BM25 plus Jev carry precision. Text typed without tone marks matches accented text, and tone-distinct words collide; `đ` is not folded, pending a recall review.
- Other formats enter only as uploads from the desktop app (the Telegram gateway carries none); their extracted text is what gets indexed. An upload without text or with a taken name is refused (OCR is out of scope). Agents read uploads and never write them.
- Scope follows the Project of the session or task, not the Agent, because Agents are shared across Projects. A task sees its own Project's Library and Knowledge plus global Knowledge; Knowledge with no Project is global. What an Agent learns about how to work stays global. A task cannot read another Project's Library or Knowledge; only Main reads across Projects.

Why: agents must find every relevant Document on their own, ranked and scoped to the Project. Rejected: embeddings for now (another model and index to keep fresh, no evidence lexical recall plus Jev falls short; revisit if measured recall is poor); a file watcher (a process per folder that can still lag); scoped `grep` alone (no ranking, cost grows with size). Cross-Project reads are deferred so context cannot leak between clients. Accepted cost: query latency grows with Library size.

## The Library's structure is a DB outline over the managed folder (ADR 0011)

Status: proposed; nothing is implemented yet.

- Structure lives in the DB over the existing folders; search is unchanged and the outline only groups results. A Part is an ordered group of Documents; a Document belongs to one Part, and Specs sit in Parts beside other Documents. "Section" is not used, because Spec headings are already "changed sections".
- A new outline seeds Part 1 Product behavior (Specs), Part 2 Operations & decisions, and Part 3 Reference. Unlisted files appear as Unsorted; linked folders stay read-only and are shown separately.
- Numbers such as 1.2 are derived at render time and never stored or put in filenames or references. References use the path (`specs/<slug>.md`, `<slug>#AC-3`), so reordering breaks nothing.
- The operator and the PM reorder and retitle through a versioned write; a stale writer is rejected and the UI rebases. Other agents only add Documents.
- Documents that agents write without approval are reverted through DB-backed document versions, not git, because an agent with file access could rewrite git history in the managed folder.
- Open conflict: ADR 0022 says Document versions live in managed Git, while this ADR and ADR 0035 point to DB-backed versions. Unresolved.
- Project dreams can mark Library notes outdated and repair links (see memory-and-improvement.md).

Why: the operator wants a numbered structure arranged with the PM. Rejected: numbered filenames (every reorder renames files, breaks references and forces reindexing, and skills write to fixed paths); ordering in frontmatter (approved Spec files refuse writes). Accepted cost: an agent writing outside the outline tool causes drift, which Unsorted absorbs.

## Skills are run-scoped and discovered live (ADR 0027)

- Skill selection is structured run input. Admission validates that each selected skill is installed and enabled; a malformed, missing or disabled selection fails with a clear error rather than being silently dropped. Skill counts and file sizes are bounded.
- Each run retains the exact loaded `SKILL.md` with its source path and hash, and executes on that snapshot even if the file changes while queued. Selection does not change the conversation's Epoch; the skill body is injected into that run only. Run records expose skill provenance without duplicating instruction bodies.
- Agents discover skills through live lexical name and description search and explicitly load what is relevant. Search and load read the installed files, not a catalog frozen in the Epoch. Loaded results stay in the run's tool trace; a later explicit load can get a newer version. Resource files a skill references are read through scoped file tools and are not frozen with it.
- Selecting or loading a skill never registers or authorizes tools. Disabled skills and tools, agent allowlists and Project scope remain authoritative.
- Sessions without discovery tools keep the static skill index in the Epoch and the bundled Workflow orchestration guidance preloaded. Sessions with discovery load it on demand (ADR 0043).
- Trials search and load the installed skills like Main (ADR 0007); a Trial reads them and never writes the live home.

Why: a frozen catalog in the Epoch goes stale until the next compaction, while a run must execute exactly what was admitted. Lexical search avoids a graph service or model-backed ranker.

## The context budget follows the model, capped at 272k (ADR 0040)

- A turn's context budget is the running model's catalog context window, never above `agent.max_context_tokens` (default 272,000). A model with a smaller window uses its window; a larger or uncatalogued model uses the cap. Compaction and the context meter use the same budget.

Why: one fixed budget compacted large-window models far too early and let small-window models overflow. The cap keeps prompt cost and latency bounded on very large windows.

## Core prompt files are bounded, and onboarding ends at an Epoch boundary (ADR 0041)

- `AGENTS.md` and `BOOTSTRAP.md` carry at most 8,000 characters into Main's prompt, `SOUL.md` and `USER.md` 4,000, `IDENTITY.md` 2,000. Saving a longer file through RushDino is refused with both sizes; a file edited longer outside RushDino reaches the prompt cut and marked.
- `BOOTSTRAP.md` leads the prompt until `IDENTITY.md` differs from its template. The switch to `AGENTS.md`, and the deletion of `BOOTSTRAP.md`, happen only when a new Epoch is frozen (a conversation's first turn, a compaction, a reset, or idle/Dreaming maintenance), so a running turn's prompt never changes.

Why: unbounded hand-written files grew every request, and the old rule deleted `BOOTSTRAP.md` only on the cron path, leaving Main's chat on the onboarding prompt.

## A bound prompt changes only at an owner-controlled boundary (ADR 0042)

- Once a conversation is bound to an Epoch, nothing rebinds it before its next successful compaction, reset or eligible idle/Dreaming maintenance boundary: no per-turn checks for missing prompt sections or retired wording. A Project coordinator session builds its prompt snapshot only when it has no binding.

Why: the contract checks multiplied with every prompt change, each a hidden rebind that broke the cache and made prompt behavior hard to predict. Long-lived conversations adopt instructions at defined maintenance boundaries, not arbitrary turn-time checks.

## Main's prompt keeps identity and rules; specialist guidance lives in skills (ADR 0043)

- Main's system prompt carries its identity files, language, safety, the short tool and reply rules, response synthesis, the teammate list, Guidance, user preferences and Pinned instructions. It also says that RushDino is driven with the `rushdino` CLI (ADR 0045).
- Project coordination and team management (the `team-coordination` skill) and Task and Workflow orchestration (the `workflow-orchestration` skill) are loaded on demand; the prompt keeps a one-line pointer to each. Sessions without skill discovery keep the orchestration guidance preloaded.

Why: the operational guidance cost several thousand tokens on every turn, most of which never coordinate anything. The cost is one extra `skill_load` call on turns that do.


## Conversation facts follow a durable post-turn queue (ADR 0071)

Assistant-turn messages and their pending Knowledge extraction commit together. A background worker extracts them in conversation order, retries failures with backoff, and resumes after restart; failures in one conversation do not hold up others. After eight failed attempts it retains and logs the failed item for repair and advances that conversation. The next turn may start before its predecessor's facts are available, and its user-message extraction may precede them. Each background attempt has its own trace linked to the originating turn, so its model cost remains attributable without extending the finished turn.

Why: model extraction can take much longer than delivering an answer. Persisting the work separately keeps the reply responsive without losing extraction on a restart. Accepted cost: Knowledge is eventually consistent and pending work can accumulate while extraction is unavailable.
