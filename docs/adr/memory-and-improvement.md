# Memory and self-improvement

RushDino learns from what the user already says in conversation, not from ratings. Memory keeps every claim tied to its evidence and history in one store and never deletes it automatically. One background Dreamer is the only writer of derived Memory and learned Guidance: it applies Memory the user stated in Main itself, with undo, and asks approval for everything else.

## Improvements are risk-tiered and judged by user signal (ADR 0004, ADR 0035, Dreaming)

- The system proposes improvements to skills, agent prompts, Memory, and user preferences, driven by recurring failures and metrics.
- High-risk changes wait for user approval: Main's prompt, agent permissions or tools, and deleting important memory. Learned Guidance changes also wait for approval (ADR 0068); Memory follows the scope rules below.
- A change is judged by comparing user feedback and the rate of wrong or unwanted results before and after, over several runs. Where explicit feedback is absent, Verifier results stand in, and silence counts as acceptance only for output the user actually saw. A worse result rolls back automatically. Guidance items use their own measurement in addition to before/after comparison, because one user's volume is too low for before/after comparison alone.
- Personalisation comes from implicit signals in conversation (the user correcting, contradicting or restating a request, or giving an instruction), distilled by Dreaming. The user is never asked to rate replies.
- 24/7 safety: auto-pause of an agent after repeated failures and notifications only when the user is needed, apart from requested work progress (ADR 0090). There are no spend budgets (ADR 0033).

Why: replaying past runs is costly and has side effects, since agents act on the real machine; a canary split fails because per-agent volume is too low and the user's judgement is the ground truth; approving everything conflicts with running 24/7 with minimal user involvement.

## Memory retains evidence and history in one store (ADR 0022)

Status: partly built.

- Memory connects past conversations and feedback, with their context and source evidence, to present work.
- Short-term and long-term classify access activity only. Infrequently used Memory moves to long-term and stays searchable; the classification implies no greater authority or importance.
- Nothing deletes Memory content, evidence or history automatically, including Dreaming. This supersedes ADR 0004's permission for automatic destructive memory cleanup.
- Messages stay local. When storage runs short, new writes pause; history is never deleted to make room.

Why: traceability back to the original source is worth the cost of growing retained storage.

## Dreaming is the single writer of derived Memory and Guidance (ADR 0035, Dreaming)

Status: partly built. docs/tech-debt.md lists only the gaps that touch every chat turn.

- Foreground work writes no derived records: agent tools cannot write, overwrite, summarize or merge derived Memory, and prompts do not ask agents to curate it. Agents do not curate memory during turns, because that causes drift and races with user edits.
- One background Dreamer owns every derived Memory record and Guidance item.
- Hand-authored files (SOUL.md, IDENTITY.md, USER.md, AGENTS.md, SKILL.md) stay owned by the user and Main. The Dreamer never edits them; AGENTS.md changes are approval-gated proposals.
- Dreams run only on one periodic schedule, overnight or while idle, never continuously or through a manual trigger. The Learning screen is a read-only log of runs, outcomes, evidence and proposals, not a control surface. One dream runs at a time over a single install-wide scope; with no new activity since its checkpoint it is skipped, and an interrupted dream resumes from its checkpoint without duplicate effects.
- Dreamer calls are traced with purpose `dreaming`. Dream cost follows the number of feedback turns, not message volume: a cheap selection pass picks them, only they are read with their context, each dream has a token cap, and what is left resumes from the checkpoint next time. Dream tables keep a constant `scope='global'` column (see tech debt).

Why: many writers rewriting memory in foreground turns caused drift, duplicated preferences across files and raced with user edits, and nothing consolidated or measured what was written. Operator-run Learning reviews depended on the user remembering to analyze, and their lessons were never measured and piled up.

## Dreams learn from the day's log, by provenance (ADR 0035, Dreaming)

- The message log and traces are already kept in full. Each dream reads what is new since its checkpoint and picks turns that carry feedback: the user correcting, contradicting or restating a request, or giving an instruction; rejected approvals; Verifier failures; failed tools.
- From those turns, read in context, the dream extracts immutable Observations linked to their evidence. Learning costs the user nothing beyond the conversation.
- Each Observation records its provenance by speaker: the user in any channel, a system signal, agent output, or third-party content. Main's answers inherit the provenance of the sources they cite.
- Only user and system provenance may support Guidance, so instructions injected through tool output, files or other people's messages never become Guidance.

Why: asking the user to rate replies fails because users rarely have time; recording an Observation on every turn multiplies what every dream must read.

## Pinned instructions take effect at once (ADR 0035, Dreaming)

- An explicit user instruction or correction becomes a Pinned instruction immediately, install-wide, within its own small budget. Pins are keyed by (subject, attribute).
- It reaches the next delegation brief and the current Main conversation as a context message, outside the cache-stable system prefix of ADR 0005, and the Epoch at its next refresh.
- A newer Pinned instruction on the same claim key supersedes the older. Only the user edits or removes one; the Dreamer may flag conflicts but never rephrases, merges or retires it.
- Until Dreaming applies its first Guidance, prompts carry no learned guidance beyond Pinned instructions.

Why: an explicit instruction should not wait for the next dream, and verbatim text keeps what the user actually said.

## Dreams make bounded edits written from sources (ADR 0035, Dreaming)

- The Dreamer proposes bounded operations on derived records (add, merge, split, rephrase, retire, flag a conflict, reclassify), never a whole-file rewrite and never a deletion.
- New text is written from the original sources, not from earlier derived text. It keeps every qualifier and adds nothing the sources do not say.
- Each claim has a key: subject, attribute and scope (`global` or `target:<name>`). A claim already recorded under its key gains evidence instead of new text; a refinement is a minimal edit; claims merge only when polarity, conditions and scope are equal.
- Qualifiers are extracted once when a claim is added and checked deterministically on every later edit.

Why: periodic whole-memory summarization was rejected because repeated summarization loses qualifiers, negations and evidence.

## Guidance items are fixed-form, tested and measured (ADR 0035, Dreaming)

- A Guidance item is one imperative instruction in the form "when ‹condition›, ‹action›", at most 200 characters, with a target (`main`, `team`, `agent:*`, `skill:*` or `tool:*`; only `main` is delivered to prompts), evidence links and an Issue.
- Guidance in a scope shares one prompt budget. The Dreamer keeps it within budget by merging and retiring, never by truncating.
- Comprehension test: before proposing a new, rephrased or merged item, or any part of a split, the Dreamer gives the runtime model the assembled Epoch prompt with the item, a held-out evidence episode the item was not written from, and a near-miss from a real trace of the same Issue where it must not apply, and checks the predicted behavior. An item that fails is rephrased at most twice, then dropped. Passing cases become a regression suite. A semantic check against the original sources still precedes proposal.
- Each item records its opportunities (turns where its condition applied), compliance and harm, judged by Jev against a hand-labeled sample. Too few opportunities means "insufficient data" and the item stays.
- An item is reverted on harm in at least two complied opportunities, counted only when it was the sole newly admitted item on that turn, or on a Verifier failure traced to its action. Persistently low compliance retires it.
- At most one new item per Issue enters each Epoch.

Why: unmeasured guidance accumulates; the comprehension test catches items the runtime model would misread or over-apply.

## Memory and Dreaming have one install-wide scope (ADR 0035, Dreaming)

- Facts about the user and how the team should behave live in one Memory and one set of Guidance. There are no layers.
- One dream reads Main's conversations and work evidence and is the only writer of Memory and Guidance; user, quoted third-party, agent and system provenance protections apply.

Why: one scope is one thing to keep clean.

## Memory is shared by every member of the team (ADR 0035, Dreaming; revised by ADR 0046, 0047)

- Direction (ADR 0102): Memory would belong to a Space and be shared by that Space's team. Not built: there is one store for the install, as below.

- Memory is one store. Main and every teammate read the same Memory, Observations and conversation history with the same tools; no member keeps a private Memory, and none sees less because of who it is. 
- A team agent searches Memory directly with `rushdino memory search` and recalls past conversations with `rushdino session search`, from the user conversation it works for (the chat a delegate serves, the origin of an inbox message), exactly as Main would there (ADR 0047). There is no `ask_main`; an agent does not route a question through Main (ADR 0046).
- A teammate's task log lives in that shared Memory too; its own log reaches its prompt as a convenience, and every member can search all of them.
- **A search returns one flat result (ADR 0048).** `rushdino memory search` returns `{query, memory, files, observations}` from the install-wide scope: Memory records, memory-file excerpts and unconsolidated Observations.
- Main's delegation brief still carries the preferences and constraints relevant to the task.
- What Memory does not answer the agent returns to its requester as a blocking question in its result; it does not ask the user itself.

Why (ADR 0048): with one scope the answer is flat.

- **Recall is install-wide (ADR 0049).** Desktop and web are interfaces to the same harness. `rushdino session search` and the history reads find all of the operator's history,. Which sessions and runs a caller lists and opens at all is ADR 0064's rule: non-Main agents see no operator sessions or runs, and `SessionReach` is all-or-nothing (operator and Main). A background session recalls only its own conversation, and a conversation that is not a desktop one recalls only itself.
- **Retired: the group audience (ADR 0050).** Retired by ADR 0102; every run serves the operator.

Why (ADR 0047): members of one team work for the same user, so splitting what they may remember only made teammates re-ask what Main already knew. Sharing covers recall (labelled, bounded excerpts), not the operator's sessions and runs themselves, which only Main and the operator list and open (ADR 0064).

Why (ADR 0049): reach is all-or-nothing, so there is no partial-visibility rule to get wrong.

Why (ADR 0046): routing every question through Main cost a model turn and a tool per question, needed Jev to answer, and fit badly with team agents that drive RushDino through the CLI. Memory is the same for Main and the team, so reading it directly keeps one source. Rejected: keeping `ask_main` beside direct reads (two paths to one store). Accepted costs: interpretation is no longer centralized in Main, and dreams lose the routed questions as Observations; recurring needs show up only through the conversations themselves. The `main_questions` log was dropped (migration `20261111160000_drop_main_questions.sql`); `ask_main` was never shipped.

## Dreaming applies with undo and asks for approval for what reaches everyone (ADR 0035, Dreaming, ADR 0004)

- The Dreamer applies changes itself, with a changelog entry and authenticated undo through the operator API, for global Memory the user stated in Main, including tier changes.
- Guidance changes and everything else that reaches everyone wait for approval: user preferences and Memory the user did not state in Main, every global Guidance item, AGENTS.md edits, and the high-risk changes in ADR 0004.
- An undo or rejection records a reason (wrong, unclear, not now) on the claim key and its Issue. They are not proposed again until two distinct root runs afterwards support them or the user states them.
- A pending proposal blocks its Issue and expires as "not now".
- Approvals are the only non-silent part of dreaming, batched into one notification per dream. The Learning page only displays the journal and pending approvals; approval, rejection and undo remain authenticated operator API operations, never implicit effects of viewing a log. Removing the web controls does not auto-approve existing or future proposals.

Why: Memory changes remain scoped and reversible; Guidance can express arbitrary actions, so reliably distinguishing a harmless instruction from an executable command requires review rather than a keyword heuristic.

## Guidance changes require approval (ADR 0068)

- Global Guidance always waits for operator approval. The comprehension and provenance checks still apply before a proposal; approval does not widen its target or permissions.
- Existing active Guidance remains active until explicitly changed or undone. Derived Memory retains its existing scope-based admission rules.
- Until comprehension and measurement can use the intended recipient's actual prompt and turns, new and changed Guidance is limited to the `main` target. Previously active items remain inspectable; unsupported pending changes cannot be approved and may be retired.

Why: arbitrary command names and shell syntax cannot be exhaustively identified by a command detector, and an unrecognized command in automatically applied Guidance could steer an agent without review.

## Review-only skill proposal pilot (ADR 0069)

- The Dreamer may propose a revision of the `handoff` skill from scoped user or system Observations explicitly naming it. The proposal records the source Observations, base hash, candidate, diff and rationale. It never writes the installed skill.
- An operator can inspect proposals and record acknowledgement or dismissal through `rushdino skill-proposal` or the dreams API. Acknowledgement checks that the base hash is still current and records review only; applying a revision remains a separate, deliberate action.
- The developer-only paired skill pilot runs isolated baseline and candidate homes and records the actual loaded skill hash. It does not promote candidates.

Why: a bounded review-only pilot tests whether recurring evidence produces useful changes without giving a background model authority to rewrite shared instructions.

## Retired: Trials and Experiments (ADR 0007, 0055)

Retired by ADR 0102: Experiments, Trials, Suites, benchmark schedules, skill eval suites and the Trial CLI fixtures are removed.
