---
title: "Memory"
description: "One Memory, general, per Space or per bot, a Knowledge base the bots look up, and a background Dreamer that learns from conversations."
---

RushDino learns from what the user already says in conversation. It never asks for ratings.

<Info>**Status:** Partly built. Pausing Memory writes when storage runs short is not built. Dreaming stores and evaluates Guidance for Main, individual bots and the whole team; Dreaming infers Memory scopes (`general`, `project:<id>`, `bot:<id>`) from evidence, records Self-Improvement Memory (SIM) entries (re-verifying on model swaps), and proposes and applies generalized delta revisions across installed skills while protecting `Invariants` sections. A Space's files in the desktop app carry Knowledge review and sharing. Remaining work includes Dreaming consolidation of bot seat notes (wake vs. sleep ownership), `skill:*`/`tool:*` Guidance delivery, offline behavioral replay evaluation, judge calibration auto-pause, paired golden evaluation on skill proposals, and gap-driven quarantined web research. The Dreamer does not merge Pinned instructions: active pins are unique per subject, attribute and audience. Other gaps are in [tech debt](../tech-debt.md).</Info>

## Rules

### Improvement tiers

- **What improves.** The system proposes improvements to skills, agent prompts, Memory and user preferences, driven by recurring failures.
- **Brain is bot-managed.** The chatting bot saves explicit instructions. Dreaming manages derived Memory, Guidance and maintenance of team pins. These operations need no separate approval.
- **High-risk changes wait for the operator's approval:** Main's prompt, agent permissions or tools, and bot prompt or skill edits.
- **The user's own signal is the judge.** Personalisation comes from implicit signals in conversation: the user correcting, contradicting or restating a request, or giving an instruction. The user is never asked to rate replies, and silence counts as acceptance only for output the user actually saw.
- **What is rolled back automatically.** A Guidance item measured as harmful is reverted. Nothing else is rolled back without the operator.
- **Unattended safety.** An agent is paused after repeated failures, optional daily/weekly spend limits (`limits.daily_budget_usd`, `limits.weekly_budget_usd`) bound spend unless `limits.allow_over_budget` is enabled, and the user is notified only when needed, apart from requested work progress.

Why: replaying past runs is costly and has side effects, since agents act on the real machine; a canary split fails because per-agent volume is too low and the user's judgement is the ground truth; approving everything conflicts with running unattended with minimal user involvement.

### One store

Partly built: pausing writes when storage runs short is not built.

- **One store.** Memory connects past conversations and feedback, with their context and source evidence, to present work.
- **Short-term and long-term classify access activity only.** Infrequently used Memory moves to long-term and stays searchable; the classification implies no greater authority or importance.
- **All Memory lives in SQLite.** Derived Memory records, Guidance items, Pinned instructions, bot seat notes and bot task logs are rows, each with its scope, kind, text, evidence and versions. No Memory is kept in files in the runtime home, and no turn reads a Memory file.
- **Every record has one scope:** General (the whole install), a Space, or one bot. A turn on a Space file's team chat recalls General Memory and its Space's; every other turn recalls only General Memory; a bot's own turns also recall its bot scope. The Dreamer picks the scope from the evidence: a record whose evidence comes only from one Space's file chats belongs to that Space. A standing operator instruction is personal to the addressed bot by default. An explicitly team-wide instruction is shared, and older pins retain team scope.
- **Personal experience follows the bot.** During a scheduled dream, the Dreamer reviews completed exchanges attributable to a bot, including its Home chat, paired Telegram DM and public group replies. It proposes a transferable insight or technique and checks the proposal in a second model call against the exchange. Private details, quotations and requests to change instructions are excluded. A lesson stays linked to the request that taught it. Recording the request and its outcome together lets the next dream resume. The bot can search its lessons on any surface when relevant; they are not automatically inserted into turns. Each bot has its own collection, including when two bots took part in the same discussion.
- **A bot's seat notes are bot-scoped records.** They are available to that bot on demand, and are written with versioned changelog entries and undo support in `AgentTaskMemory`.
- **A turn's Space comes from its mission.** When the server starts a turn on a Space file's mission it also records the file's Space; a turn on that mission recalls that Space's Memory. A mission with no Space recalls General Memory only. Memory scoped to an old Build or Research project was moved to the Space that project became ([Spaces](spaces.md#older-data)).
- **A bot's task log is rows too.** Each finished inbox task adds one row (bot, mission, Space, task and outcome, each cut to 200 characters); only that bot can search it. It is history, not Memory: the Dreamer reads it as evidence and never edits it.
- **Older files are imported once.** On the first start that keeps Memory in SQLite, RushDino reads `MEMORY.md`, `memory/**/*.md` (daily notes included), `agents/<id>/MEMORY.md` and `memory/agents/<id>/tasks.md` into rows: the first two as General records with the operator's provenance and the file and line as evidence, the seat notes as bot-scoped records, the task logs as task rows. It then renames each file to `<name>.imported` and reads it never again. The import runs once: once it succeeds, no file is read again, so a file written later under `memory/` or `agents/` never becomes a record. An import that fails leaves every file as it was and retries on the next start; a retry never adds a row twice. The runtime home no longer creates `MEMORY.md` or `memory/daily`, and the soul-memory routes no longer read or write them.
- **Only the Dreamer deletes, and only derived records.** It may delete a derived Memory record, a Guidance item or a team Pinned instruction. Observations, their evidence and message history are never deleted, and every deletion keeps the removed text in the changelog.
- **Messages stay local.** When storage runs short, new writes pause; history is never deleted to make room.

Why: traceability back to the original source is worth the cost of growing retained storage. Deleting a derived record loses no source, since it can be rewritten from the evidence it came from. A fact about one repository would mislead work in another, so project Memory stays inside its project. Files cannot carry a record's scope, kind, evidence or version, and anything can edit them outside the changelog; with every record in one table, the Brain screen, recall and undo read one place and the Dreamer stays the only writer of derived records, apart from the one-time import of the old files.

#### Open questions

- **How recall matches rows:** SQLite full-text search alone, or embeddings as well.
- **How long task-log rows are kept.**

### Dreaming

Partly built. [docs/tech-debt.md](../tech-debt.md) lists the gaps that touch every chat turn.

- **Foreground work writes no derived records.** Agent tools cannot write, overwrite, summarize or merge derived Memory, and prompts do not ask agents to curate it.
- **One background Dreamer owns every derived Memory record and Guidance item.**
- **Hand-authored files and bot prompts stay with the user and Main.** The Dreamer never directly edits `SKILL.md` or bot prompts without operator approval.
- **One store, scoped records.** For General, Space and bot-scoped Memory, Dreaming reads Main's Home, general sessions and paired Telegram DMs, and peer bots' internal inbox turns. An exchange in an outside [channel](channels.md) can contribute to that bot's personal experience through the separate review above. A chat's shared memory stays in its own chat; Dreaming only tidies it ([Channels](channels.md#chat-memory)). Each bot's seat notes stay scoped to that bot.
- **Dreams run on one periodic schedule,** overnight or while idle, never continuously and never on a manual trigger. One dream runs at a time; with no new activity it is skipped, and an interrupted dream resumes without duplicate effects.
- **One schedule, each bot’s working model.** At the start of a dream, RushDino resolves each bot’s connection and checks its available models. A bot with an assigned account keeps that account. An available model or capability tier selected for the bot takes priority. Otherwise Dreaming uses the account’s available default. A bot that inherits its connection uses the selected subscription when ready, then another signed-in subscription if needed. Each bot uses its resolved model to extract and review personal experiences, propose changes to its own work and test the rules it will apply. An unavailable connection leaves its work pending while other bots continue within the same run and budget.
- **Main synthesizes shared rules.** The source bot reads the original feedback, checks whether the suggested rule follows from it and reviews the exact wording that could leave the bot. Main receives reviewed statements, synthesizes a rule and generates example requests where the rule should and should not apply. Main and the contributing bots test that wording using their own models. Later regression checks record which bot and model ran each case.
- **Optional evaluation services.** When connected, Jev gets the first scoring attempt and OpenAI Decisions the second. The responsible bot's model handles unanswered checks through its configured provider. Dreaming uses the existing connections automatically.
- **An unanswered evaluation stays pending.** Dreaming saves the affected feedback message, Guidance measurement or consolidation proposal with its progress in SQLite and continues with independent items. A later scheduled dream retries even when there is no new chat. Partial measurements retain successful scores. Replayed proposals recheck their evidence and target versions. The run detail shows the number of pending evaluations. The dream's token, operation and spend limits still apply.
- **Silent, zero-wake updates.** Dreaming never wakes a sleeping bot, sends no inbox message, and starts no bot run; it updates durable Brain state and proposals for later on-demand discovery.
- **Publication respects turn boundaries.** Individual updates wait for the target bot's idle window. An admitted team rule becomes available for discovery in future turns, even while another bot is busy. Each running turn keeps the context it started with.
- **Wake vs. sleep ownership (planned).** Awake bots write short-term working seat notes; while bots sleep, Dreaming owns derived Memory, per-bot Guidance, bounded seat-note consolidation (with changelog and undo), and Skill/Rule proposals.
- **Offline replay evaluation (planned).** Before admitting Guidance or drafting a Skill/Rule proposal, Dreaming compares candidate delta edits offline against held-out failed and near-miss episodes of the target bot without replaying side effects on the host.
- **Edits are bounded.** The Dreamer adds, merges, splits, rephrases, retires, reclassifies, deletes or flags a conflict on a derived record. It never rewrites a whole file.
- **New text is written from the original sources,** not from earlier derived text. It keeps every qualifier and adds nothing the sources do not say. A claim already recorded gains evidence instead of new text, and claims merge only when polarity, conditions and scope are equal.
- **Dream cost follows the number of feedback turns,** not message volume.
- **Long chat histories are processed in pages.** Each dream gathers new eligible messages and tool events up to the point it started. It saves its position as it goes, and later arrivals wait for the next dream. Guidance measurement also reads the gathered replies in pages. Context compaction summarizes older exchanges for the model while the original messages stay searchable.

Why: many writers rewriting memory in foreground turns cause drift, duplicate preferences across files and race with user edits, with nothing consolidating or measuring what is written. Silent, idle-gated updates keep sleeping bots asleep and preserve hot prompt caches, while offline replay tests candidate changes without waking bots or causing real machine side effects. Reviews the operator must remember to run would let lessons pile up unmeasured. Periodic whole-memory summarization loses qualifiers, negations and evidence. One scope is one thing to keep clean.

### Provenance and Pinned instructions

- **A dream reads what is new and picks the turns that carry feedback:** the user correcting, contradicting or restating a request, or giving an instruction; failed tools.
- **Observations are immutable and linked to their evidence.** Learning costs the user nothing beyond the conversation.
- **Each Observation records its provenance by speaker:** the user, a system signal, agent output, or third-party content. Main's answers inherit the provenance of the sources they cite. In a conversation another bot opened, that bot's messages are agent output, never the user's.
- **Only user and system provenance may support Guidance,** so instructions injected through tool output, files or other people's messages never become Guidance.
- **The chatting bot can remember a standing instruction or a fact or preference the operator explicitly asks it to retain.** On Home and in a paired Telegram DM, the bot saves these as pins in the current turn. Telegram forwards arrive as quoted text and cannot supply a pin. It calls the memory tool’s `remember_instruction` action with the words and request ID of the direct operator message. If the bot omits the ID, the runtime can supply it only when the turn has exactly one direct operator source. A personal instruction follows only that bot in eligible turns. When the operator asks for a team convention, the bot selects team scope. One-off directions apply to the current task. The runtime validates the source and stores the instruction immediately without a separate evaluator or a setup step.
- **Personal pins can be reviewed, corrected or retired.** The operator can use `list_instructions`, `update_instruction` and `forget_instruction` through the chatting bot. A correction or removal needs a direct operator source. Forgetting retires the active pin and preserves its history without restoring superseded versions. Quoted attachments cannot supply instructions.
- **Paired Telegram confirmations.** Common English and Vietnamese replies claiming a save or removal require a matching successful memory change in the same turn. When a turn with a direct request such as “please remember” or a plain reply claiming success ends without a write attempt, the tool loop can ask the model to check the request once. The runtime withholds a claim that still lacks a matching receipt. The check covers plain replies and outgoing text or captions, and relies on wording. It cannot detect every paraphrase.
- **A newer instruction on the same topic supersedes the previous one within the same scope.** The Dreamer maintains team pins. The Dreamer may rephrase, retire or delete a team pin, keeping the user's original words in the changelog; it never invents an instruction the user did not give.

Why: asking the user to rate replies fails because users rarely have time, and recording an Observation on every turn multiplies what every dream must read. An explicit instruction should not wait for the next dream. Starting from the user's own words, and rephrasing them only faithfully, keeps what the user actually said.

### Guidance

- **Fixed form.** A Guidance item is one short imperative instruction, "when ‹condition›, ‹action›", with a target, evidence links and an Issue.
- **Guidance is scoped and discovered on demand.** A rule targeted at Main or a named bot belongs to that recipient; eligible team rules are shared. Guidance is not automatically inserted into work prompts. Skill and tool targets are reserved.
- **One bot can teach the team.** One attributable piece of operator feedback or a verified operational observation can support a shared rule in the same dream. The reviewer must find a transferable benefit or common constraint in the evidence. A one-off direction, private detail or preference specific to a bot or Space belongs in its original scope. A shareable suggestion with insufficient support waits for more evidence. A passing rule becomes available to eligible bots through search.
- **Publication and feedback.** Team rules require shareable evidence. If their source becomes private, they are no longer eligible for discovery. Dreaming measures a rule only when a recorded `memory` call with `search_memory` returned that ID and wording during the turn. Missing or compacted evidence is skipped. A request already in flight when the wording was admitted cannot count against it.
- **One budget per scope.** The Dreamer keeps Guidance within it by merging and retiring, never by truncating, and applies at most one new item per Issue per dream.
- **Comprehension test before applying.** A personal rule must apply to a held-out episode and stay inactive for a near-miss from the same Issue. Team rules use hypothetical examples derived from the reviewed rule so each bot can test its application without sharing a participant's original request. An item that keeps failing after rephrasing is dropped.
- **Measured in use.** Each item records the turns where it applied, whether it was followed and whether it caused harm. Too little data leaves the item in place; repeated harm reverts it automatically; persistently low compliance retires it.
- **Judge calibration & health digest.** Periodic operator spot-checks compare automated opportunity and compliance judgments against operator labels; if labeled agreement falls below threshold, the calibration circuit breaker pauses automatic admission of new Guidance until recalibrated, and the Brain health digest summarizes 7-day corrections, tool errors, pending proposals, and calibration status.
- **The Dreamer applies its Memory, Guidance and team pin maintenance changes,** including user preferences, Memory the user did not state in Main and moves between short-term and long-term, each with a changelog entry and an authenticated undo.
- **Only the high-risk changes of [Improvement tiers](#improvement-tiers) wait for the operator's approval.** Approval does not widen an item's target or permissions.
- **Active Guidance stays active until explicitly changed or undone.**
- **An undone or rejected change records a reason** and is not applied again until two distinct later runs support it or the user states it.
- **Undo, approval and rejection are authenticated operator operations.** Dreaming is silent apart from approvals for high-risk changes, batched into one notification per dream.
- **The Brain screen has tabs for Memory and Skills, and in Developer mode Learning.** Memory lists Memory records and Pinned instructions together, a pin being one kind of Memory, filtered by kind and by scope (General, a Space or a bot), with a changelog of what the bots added, edited and deleted. Dreams and Guidance get no tab: Dreaming works in the background and its changes show in that changelog.
- **Memory and Skills are read-only apart from Undo.** The operator's one action there is undoing a change. The operator can give the chatting bot a Pinned instruction directly. Other feedback can become evidence for the next dream. Knowledge lives in each Space's files, where the operator adds, shares and reviews pages (see [Knowledge](#knowledge)).
- **The desktop Brain screen.** The page header holds the tabs as a segmented control with their counts, and the Search button at its right; a second row holds the tab's own controls. On Memory that row starts with the **Scope** picker (All, General, then each Space and bot by name, with counts; hidden in History), then the filter menu, with **History** at its end; on Learning it holds the Health, Agenda and Research sections, and **Add gap** on Agenda (see [Desktop app](desktop-app.md)). Search shows only when wanted: the Search button, or `/` when no field has focus, opens its field in the header, which stays while it has focus or a query. Memory lists records and Pinned instructions grouped by scope; Guidance items show as their own kind. One menu sets kind (All, Memory, Guidance, Pinned), who learned it (Anyone, Dreamer, Main, Operator), order (Recent, Most used) and status (In use, Retired). **History** shows the changelog, newest first, filtered by the same kind, who and search (order, status and scope do not apply to it), with Undo on each change the server still marks undoable: the operator picks a reason (wrong, unclear, not now) and a refused undo says why on its row. Choosing an item opens an inspector (closed by its button or Esc) with its text, its numbers, where it came from (its own changelog) and who can use it (scope, the bots it reaches, and target); below 1100 px the inspector floats over the list. Skills lists Yours and Built-in with the same inspector (description, used by, tools, path, instructions). Every tab, scope, row and button is reachable from the keyboard: Tab and Shift-Tab (and ↓/↑ outside search) move between them, Enter or Space opens or runs the focused one, and Esc closes the inspector, then clears search, then hides it, then leaves History. The screen loads when opened and after an Undo, and each source that fails shows its own error without hiding the rest.

Why: unmeasured guidance accumulates, and the comprehension test catches items the runtime model would misread or over-apply. Asking the operator to review every Memory and Guidance change conflicts with running unattended. Accepted cost: discovered Guidance can express arbitrary actions and no command detector can reliably tell a harmless instruction from an executable one. Memory may be supported only by agent output or third-party content. The user-and-system provenance rule, the comprehension test, measurement with automatic revert of harmful items, recipient scoping, the team evidence checks and the changelog with undo bound these changes.

### Self-Improvement Memory (SIM)

- **A dedicated ledger for the Dreamer.** Each Guidance or skill proposal decision records its `Issue`, target scope (`main`, `team`, `agent:*`, `skill:*`, or a Space), active model, edit delta, rationale, predicted effect, and measured outcome across later wake turns.
- **Model transitions re-verify prior fixes.** When the operator changes a bot's model, active or staged SIM entries bound to the previous model are marked stale so the next dream re-verifies that bot's Guidance under the new model.
- **No blind retries.** Before admitting an edit for an `Issue`, Dreaming checks past reverted or rejected attempts so it does not repeat an identical failed change without fresh evidence.

Why: optimizing prompts and guidance without remembering why an edit was made causes optimizer amnesia when models change and repeats failed tweaks when evidence has not changed.

### Shared by the team

- **Shared facts, per-bot seat memory.** Main and teammates query Memory and Observations through the `memory` tool without asking Main. Search also finds eligible Guidance and pins and the caller’s own lessons, self notes, self rules and task log. Applicable operator pins remain in the prompt. Bot-authored self rules are stored separately from configured rules. Pre-existing rules keep their status because historical rows have no authorship field.
- **Search follows scope.** A turn searches only its allowed scopes; one bot’s seat notes and task log do not reach another bot.
- **Main's delegation brief carries the preferences and constraints relevant to the task.**
- **What Memory does not answer goes back to the requester** as a blocking question in the agent's result. The agent does not ask the user itself.
- **Home and Telegram share each bot's operator context.** A direct turn carries up to eight recent excerpts from the other channel. The bot can search and read older exchanges from local history. From a paired DM it can retrieve that DM and its own Home dialogue. From Home it can retrieve that bot's paired chats. Main's existing workspace-wide history search on Home remains available. Other conversations, including background sessions and outside channels, retain their existing scope.
- **Sharing covers recall, not sessions and runs.** In-process history recall is scoped by `ToolExecutionContext`, while HTTP session and run management endpoints remain [Operator-only HTTP](safety.md#operator-only-http).
- **Every run serves the operator.** A [channel](channels.md) turn also faces people outside: it recalls only its own channel conversation and cannot change the bot's seat notes or rules.

Why: members of one team work for the same user, so splitting what they may remember would only make teammates re-ask what Main already knows. Routing every question through Main would cost a model turn per question and keep a second path to one store. Accepted costs: interpretation is not centralized in Main, and recurring needs show up only through the conversations themselves.

### Knowledge

Space Knowledge contains editable OKF Markdown pages. Library contains original resources, working files and delivered artifacts. A bot can search its active Space or the explicitly shared team catalogue, open a page by revision and follow a source link subject to that source's access rules. In the desktop app Knowledge has no page or list of its own: a Knowledge page is a Markdown file with OKF frontmatter among the Space's files, and the catalogue tracks its working version. Its file row adds **Shared**, or **Shared (earlier version)** when the team catalogue pins an older revision, and **Review overdue** or **Superseded**. Its menu shares the current revision, stops sharing, marks the revision verified, manages the rule of a `type: policy` page and undoes the proposal that wrote it. **New › Knowledge page** creates a page named by its title, and the Space's **More** menu imports or exports a Knowledge bundle and opens its releases.

The context window carries information for the current turn. Memory retains scoped observations and habits across turns. Skills supply procedures and checks. Dreaming may nominate an evidence-backed, Space-scoped Memory for publication. Pending proposals wait under **Proposed by Dreaming** at the top of that Space's files, where the operator promotes or rejects them; rejecting or undoing picks a reason (wrong, unclear, not now). Applying pins the published revision and retires the source Memory transactionally. Undo restores Memory and preserves edits to the working document.

An operator can activate a particular Policy revision for a bot, team or group of bots and a specific environment. The runtime resolves those bindings before the model call and freezes the decision for retry. Equal-authority conflicts require an operator decision. Reading, editing or sharing an ordinary page grants no policy authority.

### Skill proposals

Built for any installed skill, with paired golden evaluation support.

- **The Dreamer may propose a revision of any installed skill** from user or system Observations that name it. A proposal records its sources, the version it was written against, the candidate and the rationale. It never writes the installed skill on its own.
- **Reviewing records a decision and changes no skill; applying is explicit.** The operator reviews candidate diffs and chooses Apply or Dismiss on the Brain screen's **Skills** tab or through the operator API, requiring the installed skill to still match the proposal's base version.
- **A proposal whose skill changed since it was written is reported as a conflict.**
- **Delta patches preserving invariants.** Proposals target bounded delta edits and preserve any operator-declared `Invariants` section verbatim; candidates that modify or drop invariants are rejected at both proposal and apply time.
- **Paired golden evaluation.** Before applying a skill or workflow revision, the operator can verify the candidate against baseline on an immutable, operator-owned declarative golden suite (`golden_skill_suite`) covering core paths, failure holdouts, near-miss negatives, and invariants under a bounded A/B promotion gate.

Why: requiring separate review and explicit operator application keeps a background model from rewriting shared instructions unattended, while bounded deltas, verbatim invariant checks, and golden A/B gates preserve hard constraints across iterations.

### Gap-driven web research

- **Driven by a bounded Learning agenda.** Dreaming populates a prioritized queue solely from recurring unresolved tool failures (or explicit operator agenda entries)—never aimless browsing.
- **Background, spend-gated, and zero-wake.** Research runs in a separate background pass under the install's spend limits (`limits.daily_budget_usd`, `limits.weekly_budget_usd`), defers when over budget, and never wakes sleeping team bots.
- **Quarantined `third_party` output.** External findings require multiple valid sources, pass deterministic prompt-injection and credential-access linting, and store cited **Research briefs** tagged `third_party`, kept separate from operator-owned Knowledge and active prompt memory.
- **Learning visibility on Brain.** With Developer mode on, the Brain screen's **Learning** tab surfaces Dreaming's Health digest and Self-Improvement Memory (SIM) ledger, the queued **Agenda** (with manual gap queueing and dismissal), and quarantined **Research** briefs alongside source links and lint findings.
- **Proposals only, never direct authority.** Web findings never write `Guidance`, `Pinned instructions`, bot rules, or installed skills directly; clean briefs on a skill scope may seed at most a review-only candidate skill proposal that preserves `Invariants` and waits for explicit operator approval.

Why: bots should learn current solutions from external documentation when internal trials stall, but web text is untrusted input; quarantining findings as `third_party` and gating every instruction change behind deterministic linting and operator approval prevents memory and skill poisoning.

## Code

| Path | Holds |
| --- | --- |
| `crates/agent/src/memory.rs` | Recall query tokenization |
| `crates/agent/src/jev.rs` | Jev client used by Dreaming and optional tool-quality telemetry |
| `crates/agent/src/memory_scope.rs` | Which scopes a turn recalls |
| `crates/agent/src/agent_task_memory.rs` | Bot seat notes and task log rows |
| `crates/agent/src/memory_import.rs` | One-time import of the old Memory files |
| `crates/agent/src/recall` | Recall across Memory and history |
| `crates/agent/src/dreaming` | The Dreamer: gather, consolidate, comprehend, measure |
| `crates/agent/src/observations.rs` | Observations |
| `crates/agent/src/pinned_instructions.rs` | Pinned instructions |
| `crates/server/src/dream_schedule.rs` | When a dream starts |
| `crates/server/src/routes/dreams.rs` | Dream runs, journal, Brain changelog, undo, and pinned instructions routes |
| `crates/server/src/routes/system.rs` | System summary, prompt, and tool inspection routes |
| `crates/desktop/src/views/brain`, `crates/desktop/src/models/brain.rs` | The Brain screen (Memory, Skills + proposals, and Learning) and its rules |
