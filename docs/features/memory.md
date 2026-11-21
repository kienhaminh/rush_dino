---
title: "Memory and Dreaming"
description: "One Memory for the install and a background Dreamer that learns from conversations."
---

RushDino learns from what the user already says in conversation. It never asks for ratings.

- **One Memory, shared by the team.** Main and every teammate read the same store with the same tools. Every claim stays tied to its evidence and history, and nothing deletes Memory automatically.
- **Dreaming is the only writer of derived Memory and Guidance.** One dream runs at a time, overnight or while idle, never on a manual trigger. Foreground work writes no derived records.
- **A dream reads the turns that carry feedback:** a correction, a restated request, an instruction, a rejected approval, a failed tool. It records them as Observations with their speaker's provenance.
- **A Pinned instruction takes effect at once.** An explicit user instruction reaches Main and the next delegation brief verbatim, without waiting for a dream.
- **Guidance is a learned instruction** in the form "when ‹condition›, ‹action›". It passes a comprehension test before it is proposed, is measured in use, and waits for the operator's approval.
- **The Dreamer applies by itself only Memory the user stated in Main,** with an undo. Everything else is a proposal.
- **Skill proposals are review-only:** the Dreamer may propose a revision of a skill and never writes the installed skill.

## Status

Partly built. Pausing Memory writes when storage runs short is not built. Only Guidance targeted at `main` is delivered. Skill proposals are a pilot limited to the `handoff` skill. Other gaps are in [tech debt](../tech-debt.md).

## Rules

### Improvements are risk-tiered and judged by user signal

- **What improves.** The system proposes improvements to skills, agent prompts, Memory and user preferences, driven by recurring failures.
- **High-risk changes wait for the operator's approval:** Main's prompt, agent permissions or tools, and deleting important Memory. Guidance changes wait too; Memory follows the rule in [Guidance is fixed-form, tested, measured and approved](#guidance-is-fixed-form-tested-measured-and-approved) for what is applied and what is asked.
- **The user's own signal is the judge.** Personalisation comes from implicit signals in conversation: the user correcting, contradicting or restating a request, or giving an instruction. The user is never asked to rate replies, and silence counts as acceptance only for output the user actually saw.
- **What is rolled back automatically.** A Guidance item measured as harmful is reverted. Nothing else is rolled back without the operator.
- **Unattended safety.** An agent is paused after repeated failures, and the user is notified only when needed, apart from requested work progress. There are no spend budgets.

Why: replaying past runs is costly and has side effects, since agents act on the real machine; a canary split fails because per-agent volume is too low and the user's judgement is the ground truth; approving everything conflicts with running unattended with minimal user involvement.

### Memory retains evidence and history in one store

Partly built: pausing writes when storage runs short is not built.

- **One store.** Memory connects past conversations and feedback, with their context and source evidence, to present work.
- **Short-term and long-term classify access activity only.** Infrequently used Memory moves to long-term and stays searchable; the classification implies no greater authority or importance.
- **Nothing deletes Memory content, evidence or history automatically,** including Dreaming.
- **Messages stay local.** When storage runs short, new writes pause; history is never deleted to make room.

Why: traceability back to the original source is worth the cost of growing retained storage.

### Dreaming is the single writer of derived Memory and Guidance

Partly built. [docs/tech-debt.md](../tech-debt.md) lists the gaps that touch every chat turn.

- **Foreground work writes no derived records.** Agent tools cannot write, overwrite, summarize or merge derived Memory, and prompts do not ask agents to curate it.
- **One background Dreamer owns every derived Memory record and Guidance item.**
- **Hand-authored files stay with the user and Main.** The Dreamer never edits SOUL.md, IDENTITY.md, USER.md, AGENTS.md or a SKILL.md; an AGENTS.md change is a proposal that waits for approval.
- **One install-wide scope.** Facts about the user and how the team should behave live in one Memory and one set of Guidance, with no layers, shared by the whole team and by every Space.
- **Dreams run on one periodic schedule,** overnight or while idle, never continuously and never on a manual trigger. One dream runs at a time; with no new activity it is skipped, and an interrupted dream resumes without duplicate effects.
- **Edits are bounded.** The Dreamer adds, merges, splits, rephrases, retires, reclassifies or flags a conflict on a derived record. It never rewrites a whole file and never deletes.
- **New text is written from the original sources,** not from earlier derived text. It keeps every qualifier and adds nothing the sources do not say. A claim already recorded gains evidence instead of new text, and claims merge only when polarity, conditions and scope are equal.
- **Dream cost follows the number of feedback turns,** not message volume.

Why: many writers rewriting memory in foreground turns cause drift, duplicate preferences across files and race with user edits, with nothing consolidating or measuring what is written. Reviews the operator must remember to run would let lessons pile up unmeasured. Periodic whole-memory summarization loses qualifiers, negations and evidence. One scope is one thing to keep clean.

### Dreams learn by provenance; Pinned instructions take effect at once

- **A dream reads what is new and picks the turns that carry feedback:** the user correcting, contradicting or restating a request, or giving an instruction; rejected approvals; failed tools.
- **Observations are immutable and linked to their evidence.** Learning costs the user nothing beyond the conversation.
- **Each Observation records its provenance by speaker:** the user, a system signal, agent output, or third-party content. Main's answers inherit the provenance of the sources they cite.
- **Only user and system provenance may support Guidance,** so instructions injected through tool output, files or other people's messages never become Guidance.
- **An explicit user instruction or correction becomes a Pinned instruction immediately,** install-wide, verbatim, within its own small budget. It reaches the next delegation brief and the current Main conversation at once, outside the cache-stable prompt prefix of [A prompt is an Epoch snapshot that changes only at a boundary](context.md#a-prompt-is-an-epoch-snapshot-that-changes-only-at-a-boundary), and the Epoch at its next refresh.
- **Only the user edits or removes a Pinned instruction.** A newer one on the same subject and attribute supersedes the older. The Dreamer may flag a conflict but never rephrases, merges or retires one.

Why: asking the user to rate replies fails because users rarely have time, and recording an Observation on every turn multiplies what every dream must read. An explicit instruction should not wait for the next dream, and verbatim text keeps what the user actually said.

### Guidance is fixed-form, tested, measured and approved

- **Fixed form.** A Guidance item is one short imperative instruction, "when ‹condition›, ‹action›", with a target, evidence links and an Issue.
- **Only the `main` target is delivered and changed.** Other targets (`team`, an agent, a skill, a tool) can be recorded, but until comprehension and measurement can use the intended recipient's actual prompt and turns, new and changed Guidance is limited to `main`, and a pending change for another target cannot be approved.
- **One budget per scope.** The Dreamer keeps Guidance within it by merging and retiring, never by truncating. At most one new item per Issue enters each Epoch.
- **Comprehension test before proposal.** The runtime model must apply the item to a held-out episode it was not written from and must not apply it to a near-miss from the same Issue. An item that keeps failing after rephrasing is dropped.
- **Measured in use.** Each item records the turns where it applied, whether it was followed and whether it caused harm. Too little data leaves the item in place; repeated harm reverts it automatically; persistently low compliance retires it.
- **The Dreamer applies by itself only Memory the user stated in Main,** including a move between short-term and long-term, with a changelog entry and an authenticated undo.
- **Everything else waits for the operator's approval:** every Guidance item, user preferences, Memory the user did not state in Main, AGENTS.md edits and the high-risk changes of [Improvements are risk-tiered and judged by user signal](#improvements-are-risk-tiered-and-judged-by-user-signal). Approval does not widen an item's target or permissions.
- **Active Guidance stays active until explicitly changed or undone.**
- **An undone or rejected change records a reason** and is not proposed again until two distinct later runs support it or the user states it. A pending proposal blocks its Issue and expires as "not now".
- **Approval, rejection and undo are authenticated operator operations.** The Learning screen only displays the journal and pending approvals; viewing it approves nothing. Approvals are the only non-silent part of dreaming, batched into one notification per dream.

Why: unmeasured guidance accumulates, and the comprehension test catches items the runtime model would misread or over-apply. Memory changes are scoped and reversible, but Guidance can express arbitrary actions: no command detector can reliably tell a harmless instruction from an executable one, so Guidance that applied itself could steer an agent without review.

### Memory is shared by every member of the team

- **One store, one view.** Main and every teammate read the same Memory, Observations and task logs with the same tools. No member keeps a private Memory, and none sees less because of who it is.
- **A team agent reads Memory directly,** through the `rushdino` CLI, from the user conversation it works for, exactly as Main would there. It does not route a question through Main.
- **A search returns one flat result** from the install-wide scope: Memory records, memory-file excerpts and Observations not yet consolidated.
- **Main's delegation brief carries the preferences and constraints relevant to the task.**
- **What Memory does not answer goes back to the requester** as a blocking question in the agent's result. The agent does not ask the user itself.
- **Recall across conversations belongs to the desktop Main conversation,** which finds all of the operator's history. Any other conversation, a background session included, recalls only itself.
- **Sharing covers recall, not sessions and runs.** Which sessions and runs a caller lists and opens is [Main manages RushDino through Main routes](safety.md#main-manages-rushdino-through-main-routes)'s rule: only the operator and Main.
- **Every run serves the operator;** there is no group audience.

Why: members of one team work for the same user, so splitting what they may remember would only make teammates re-ask what Main already knows. Routing every question through Main would cost a model turn per question and keep a second path to one store. Accepted costs: interpretation is not centralized in Main, and recurring needs show up only through the conversations themselves.

### Skill proposals are review-only

A pilot, limited to the `handoff` skill.

- **The Dreamer may propose a revision of a skill** from user or system Observations that name it. A proposal records its sources, the version it was written against, the candidate and the rationale. It never writes the installed skill.
- **Reviewing records a decision and changes no skill.** The operator records acknowledgement or dismissal through the `rushdino` CLI or the operator API; applying a revision is a separate, deliberate action.
- **A proposal whose skill changed since it was written is reported as a conflict.**
- **The Learning screen shows proposals,** their diff and evidence, and how many await review. It is not a control surface.

Why: a bounded review-only pilot tests whether recurring evidence produces useful changes without giving a background model authority to rewrite shared instructions, and operators can inspect a proposal in context without mistaking review for application.

## Where the code starts

| Path | Holds |
| --- | --- |
| `crates/agent/src/memory.rs` | Memory |
| `crates/agent/src/recall` | Recall across Memory and history |
| `crates/agent/src/dreaming` | The Dreamer: gather, consolidate, comprehend, measure |
| `crates/agent/src/observations.rs` | Observations |
| `crates/agent/src/pinned_instructions.rs` | Pinned instructions |
| `crates/server/src/dream_schedule.rs` | When a dream starts |
| `crates/server/src/routes/dreams.rs` | Dream journal and approval routes |
| `crates/cli/src/commands/skill_proposals.rs` | Review of skill proposals |
| `web/src/features/learning` | The Learning screen |
| `web/src/features/brain` | The Brain screen: core files, Memory and skills |
