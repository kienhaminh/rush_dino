# Dreaming is the single writer of derived Memory and guidance

Status: accepted design; implementation pending.

## Context

Memory and learned guidance drift because many writers rewrite them inside foreground turns. `memory_write` replaces MEMORY.md while describing itself as an append, so the model restates the whole file; the agent template asks for daily notes after every task and for tidying memory during heartbeats; per-agent task logs grow without bound and are injected each dispatch; compaction re-summarizes earlier summaries; the same preference can live in USER.md, MEMORY.md, daily notes, graph facts and lessons. Nothing consolidates, retires or measures what was written, and no user feedback is captured.

Learning ([learning reviews](../learning-reviews.md)) adds a second, operator-driven path: the user starts a review, reads findings and hand-approves lessons into a 12-lesson budget. Lessons are never measured after approval and accumulate until the budget is full.

## Decision

Foreground work only records **Observations**; one background **Dreamer** owns every derived Memory record and **Guidance item**, and replaces the operator-run Learning review and lesson approval.

- **Append-only observations.** Agent turns, user feedback (explicit 👍/👎 and corrections, implicit corrections, rejected approvals, retries, failed tools) and finished traces produce immutable Observations linked to their evidence. Agent tools cannot overwrite, summarize or merge derived Memory; `memory_write` becomes an append of one Observation. Prompts stop asking agents to curate memory.
- **One writer.** Dreaming runs when the machine is idle or overnight, from the last checkpoint. It proposes bounded operations on derived records — `add`, `merge`, `split`, `rephrase`, `retire`, `flag_conflict`, `reclassify` — never a whole-file rewrite, and never a deletion. New text is written from the original sources rather than from earlier derived text, keeps every qualifier, and adds nothing the sources do not say. A claim already recorded under the same subject, attribute and scope gains evidence instead of new text; a refinement is a minimal edit within 200 characters. Hand-authored files (SOUL.md, IDENTITY.md, USER.md, AGENTS.md, SKILL.md) stay owned by the user and Main; the Dreamer never edits them.
- **Fixed-form guidance.** A Guidance item is one instruction in the form "when ‹condition›, ‹action›", imperative, at most 200 characters, with a target (Main, team, a skill, a tool, user preferences, a Project), evidence links and an Issue. Guidance shares one prompt budget; the Dreamer keeps it within budget by merging and retiring, not by truncating.
- **Comprehension test.** Before applying a new or rephrased item, the Dreamer gives the runtime model the item and a scenario drawn from its evidence, without the expected outcome, and checks that the predicted behavior matches. An item that fails is rephrased or dropped. A semantic check against the original sources still precedes application, as the [Memory design](../design/memory.md) requires.
- **Measurement and retirement.** Each item records the Epochs that carried it. Later dreams compare its Issue's recurrence before and after adoption, with sample sizes. Items with no measurable effect after their observation window, or with a worse result, are retired; a worse result is reverted.
- **Content lives by subject.** Facts about the work (decisions, architecture, conventions, status, runbooks, research) live in Project documents: the Library and Specs. Facts about the user (preferences, working style) live in global Memory. How the team should behave in a Project lives in Guidance items targeted at that Project. Project Memory keeps references and evidence to documents, not copies of them.
- **A global dream and one dream per Project.** The global dream processes Main's conversations with the user and is the only writer of global Memory and global Guidance. Each Project has its own dream session, which writes that Project's Guidance and organizes its documents. A Project dream may raise Observations about the user to the global dream; only the global dream turns them into global Memory. The global dream never edits Project documents. All dreams run on one periodic schedule, overnight or while idle, never continuously; a Project with no new activity since its checkpoint is skipped.
- **Project dream permissions.** A Project dream reorganizes the RushDino-managed Library (notes, research, runbooks) itself, versioned with undo. Files the user authored or that live in the repository (its AGENTS.md, approved Specs, READMEs) only receive proposed edits that wait for approval.
- **Agents learn the user through Main.** Team agents do not read global Memory directly. First, Main's delegation brief carries the preferences and constraints relevant to the task. Second, an agent with a remaining question asks Main, which searches Memory and answers with its sources, asking the user only when Memory has no answer. Third, every question and answer is recorded as an Observation, so dreams turn recurring questions into Guidance and the same question stops being asked.
- **Apply with undo, approve what reaches everyone.** The Dreamer applies changes itself with a changelog entry and one-click undo. Changes that reach the whole team, or that propose an AGENTS.md edit, wait for user approval. Larger configuration changes are suggested as an Experiment, never promoted by the Dreamer.

## Considered options

- **Keep operator-run Learning reviews**: rejected; it depends on the user remembering to analyze, approves guidance that is never measured and lets lessons pile up.
- **Let agents curate memory during turns**: rejected; it is the cause of the drift and races with user edits.
- **Approve every Dreamer change**: rejected; it reintroduces the manual bottleneck ADR 0004 avoids for low-risk changes. Undo, measurement and the team-wide approval gate bound the risk.
- **Keep Project notes in global Memory**: rejected; work facts belong with the Project, where people and other tools can read and version them, and copies drift from their documents.
- **Let team agents read global Memory directly**: rejected; Main keeps access scope and interpretation consistent, and routing questions through Main produces the Observations that let dreams answer them in advance.
- **Periodic whole-memory summarization**: rejected; repeated summarization loses qualifiers, negations and evidence.

## Consequences

- The Learning page becomes a journal of Dreamer changes with undo, each item's measured effect and the pending team-wide approvals. The Analyze action, review history and per-finding approval are removed.
- Existing active lessons migrate to Guidance items; `learning_reviews` findings become Observations and Issues.
- Per-message feedback capture is a prerequisite. Until it exists, Verifier results, rejected approvals and user corrections in chat are the only signals, as ADR 0004 allows.
- The Dreamer's own model calls are traced with purpose `dreaming` and stop on the kill switch; interrupted dreams resume from their checkpoint without duplicate effects.
- This refines ADR 0004's memory and preference tiers and ADR 0022's nightly dreaming; their evidence-retention rules are unchanged.
