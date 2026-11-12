# Memory and self-improvement

RushDino learns from what the user already says in conversation, not from ratings. Memory keeps every claim tied to its evidence and history in one graph and never deletes it automatically. One background Dreamer is the only writer of derived Memory and learned Guidance: it applies changes within one Project itself, with undo, as well as global Memory the user stated in Main, and asks approval for everything else that reaches everyone. To see how different models behave, the operator runs the same inputs with each of them in side-by-side Trials on workspace copies; Trials compare models only and change nothing live.

## Improvements are risk-tiered and judged by user signal (ADR 0004, ADR 0035, Dreaming)

- The system proposes improvements to skills, agent prompts, Memory, user preferences and Workflows, driven by Issues and metrics.
- High-risk changes wait for user approval: Main's prompt or the coordination role's prompt, Workflow structure, agent permissions or tools, and deleting important memory. Learned Guidance changes also wait for approval (ADR 0068); Memory follows the scope rules below.
- A change is judged by comparing user feedback and the rate of wrong or unwanted results before and after, over several runs. Where explicit feedback is absent, Verifier results stand in, and silence counts as acceptance only for output the user actually saw. A worse result rolls back automatically. Guidance items use their own measurement in addition to before/after comparison, because one user's volume is too low for before/after comparison alone.
- Personalisation comes from implicit signals in conversation (the user correcting, contradicting or restating a request, or giving an instruction), distilled by Dreaming. The user is never asked to rate replies.
- 24/7 safety: auto-pause of a Workflow or agent after repeated failures, a global kill switch, and notifications only when the user is needed, apart from requested work progress and origin-linked outcomes in private Telegram (ADR 0090). There are no spend budgets (ADR 0033).

Why: replaying past runs is costly and has side effects, since agents act on the real machine; a canary split fails because per-agent volume is too low and the user's judgement is the ground truth; approving everything conflicts with running 24/7 with minimal user involvement.

## Memory retains evidence and history in one graph (ADR 0022)

Status: partly built.

- Memory is one knowledge graph connecting entities, context, time and evidence from past conversations, feedback and Documents to present work.
- Short-term and long-term classify access activity only. Infrequently used Memory moves to long-term and stays searchable; the classification implies no greater authority or importance.
- Nothing deletes Memory content, evidence or history automatically, including Dreaming. This supersedes ADR 0004's permission for automatic destructive memory cleanup.
- Messages stay local and Document versions live in managed Git. When storage runs short, new writes pause; history is never deleted to make room.

Why: traceability back to the original source is worth the cost of growing retained storage.

## Dreaming is the single writer of derived Memory and Guidance (ADR 0035, Dreaming)

Status: partly built; known gaps in the Memory (ADR 0035) section of docs/tech-debt.md.

- Foreground work writes no derived records: agent tools cannot write, overwrite, summarize or merge derived Memory, and prompts do not ask agents to curate it. Agents do not curate memory during turns, because that causes drift and races with user edits. Writing Library Documents through skills remains allowed.
- One background Dreamer owns every derived Memory record and Guidance item. It replaces Learning reviews and lessons, which are removed with nothing migrated.
- Hand-authored files (SOUL.md, IDENTITY.md, USER.md, AGENTS.md, SKILL.md) stay owned by the user and Main. The Dreamer never edits them; AGENTS.md changes are approval-gated proposals.
- Dreams run on one periodic schedule, overnight or while idle, never continuously. A scope with no new activity since its checkpoint is skipped; an interrupted dream resumes from its checkpoint without duplicate effects.
- Dreamer calls are traced with purpose `dreaming` and stop on the kill switch. Dream cost follows the number of feedback turns, not message volume: a cheap selection pass picks them, only they are read with their context, each dream has a token cap, and what is left resumes from the checkpoint next time.

Why: many writers rewriting memory in foreground turns caused drift, duplicated preferences across files and raced with user edits, and nothing consolidated or measured what was written. Operator-run Learning reviews depended on the user remembering to analyze, and their lessons were never measured and piled up.

## Dreams learn from the day's log, by provenance (ADR 0035, Dreaming)

- The message log and traces are already kept in full. Each dream reads what is new since its checkpoint and picks turns that carry feedback: the user correcting, contradicting or restating a request, or giving an instruction; rejected approvals; Verifier failures; failed tools.
- From those turns, read in context, the dream extracts immutable Observations linked to their evidence. Learning costs the user nothing beyond the conversation.
- Each Observation records its provenance by speaker: the user in any channel, a system signal, agent output, or third-party content. Main's answers inherit the provenance of the sources they cite.
- Only user and system provenance may support Guidance, so instructions injected through tool output, documents or other people's messages never become Guidance.

Why: asking the user to rate replies fails because users rarely have time; recording an Observation on every turn multiplies what every dream must read.

## Pinned instructions take effect at once (ADR 0035, Dreaming)

- An explicit user instruction or correction becomes a Pinned instruction immediately, scoped to its Project or global, within its own small budget.
- It reaches the next delegation brief and the current Main conversation as a context message, outside the cache-stable system prefix of ADR 0005, and the Epoch at its next refresh.
- A newer Pinned instruction on the same claim key supersedes the older. Only the user edits or removes one; the Dreamer may flag conflicts but never rephrases, merges or retires it.
- Until Dreaming applies its first Guidance, prompts carry no learned guidance beyond Pinned instructions.

Why: an explicit instruction should not wait for the next dream, and verbatim text keeps what the user actually said.

## Dreams make bounded edits written from sources (ADR 0035, Dreaming)

- The Dreamer proposes bounded operations on derived records (add, merge, split, rephrase, retire, flag a conflict, reclassify), never a whole-file rewrite and never a deletion.
- New text is written from the original sources, not from earlier derived text. It keeps every qualifier and adds nothing the sources do not say.
- Each claim has a key: subject, attribute and structured scope. A claim already recorded under its key gains evidence instead of new text; a refinement is a minimal edit; claims merge only when polarity, conditions and scope are equal.
- Qualifiers are extracted once when a claim is added and checked deterministically on every later edit.

Why: periodic whole-memory summarization was rejected because repeated summarization loses qualifiers, negations and evidence.

## Guidance items are fixed-form, tested and measured (ADR 0035, Dreaming)

- A Guidance item is one imperative instruction in the form "when ‹condition›, ‹action›", at most 200 characters, with a target (Main, the team, a skill, a tool, user preferences, a Project, or a shared Agent within one Project), evidence links and an Issue.
- Guidance in a scope shares one prompt budget. The Dreamer keeps it within budget by merging and retiring, never by truncating.
- Comprehension test: before proposing a new, rephrased or merged item, or any part of a split, the Dreamer gives the runtime model the assembled Epoch prompt with the item, a held-out evidence episode the item was not written from, and a near-miss from a real trace of the same Issue where it must not apply, and checks the predicted behavior. An item that fails is rephrased at most twice, then dropped. Passing cases become a regression suite. A semantic check against the original sources still precedes proposal.
- Each item records its opportunities (turns where its condition applied), compliance and harm, judged by Jev against a hand-labeled sample. Too few opportunities means "insufficient data" and the item stays.
- An item is reverted on harm in at least two complied opportunities, counted only when it was the sole newly admitted item on that turn, or on a Verifier failure traced to its action. Persistently low compliance retires it.
- At most one new item per Issue enters each Epoch.

Why: unmeasured guidance accumulates; the comprehension test catches items the runtime model would misread or over-apply.

## Content lives by subject, with a global dream and one dream per Project (ADR 0035, Dreaming)

- Work facts (decisions, architecture, conventions, status, runbooks, research) live in the Project's Library and Specs. Facts about the user live in Project Memory until they hold across Projects, then in global Memory. How the team should behave in a Project lives in Guidance targeted at it.
- Project Memory keeps references and evidence to documents, not copies of them, plus short trace-backed work claims no Document states yet.
- The global dream reads Main's global conversation and is the only writer of global Memory and global Guidance; it never edits Project documents. Each Project's dream reads that Project's Main session and work and writes its Memory and Guidance.
- A Project dream may raise Observations about the user, stripped of Project entities, to the global dream. They become global Memory only when the user states the claim in Main, or when the same subject and attribute, with equal polarity and conditions, appear under two Project scopes. A raised Observation never supports global Guidance. An Isolated Project raises nothing.
- In the managed Library a Project dream itself only marks contradicted notes outdated (metadata, not file content) and repairs links. Merges, splits and moves are proposals that the user or Main applies through the outline and document versions of ADR 0011; until those exist, the Project dream only marks and repairs. Documents with any human edit, changed recently, or in the repository (its AGENTS.md, approved Specs, READMEs) only receive proposed edits.

Why: keeping Project notes in global Memory was rejected because work facts belong with the Project, where people and other tools can read and version them, and copies drift from their documents.

## Memory is shared by every member of the workspace (ADR 0035, Dreaming; revised by ADR 0046, 0047)

- Memory is one store for the workspace. Main and every teammate read the same Memory, Observations and conversation history with the same tools; no member keeps a private Memory, and none sees less because of who it is. Scope narrows what is relevant, not who may read it: a run in a Project reads global Memory and that Project's.
- A team agent searches Memory directly with `rushdino memory search` and recalls past conversations with `rushdino session search`, from the user conversation it works for (the chat a delegate serves, the origin of an inbox message), exactly as Main would there (ADR 0047). There is no `ask_main`; an agent does not route a question through Main (ADR 0046).
- A teammate's task log lives in that shared Memory too; its own log reaches its prompt as a convenience, and every member can search all of them.
- **A search returns two labelled layers (ADR 0048).** `project` holds the running Project's own Memory records and unconsolidated Observations, with the Project's id and name; `global` holds the user's Memory across all work: global records, Observations and memory-file excerpts. A run outside any Project gets `global` plus `projects`, one labelled layer per Project with a match (ADR 0049), except in a conversation other people read (an unlinked chat), which gets no Project Memory; a Telegram group gets no Memory at all (ADR 0050). The result states the precedence: Project Memory is about that Project only and wins for its work where the layers conflict; one Project's Memory is never applied to another or to the user in general. `rushdino memory search --layer all|project|global` picks layers; an agent inside a Project always reads its own Project's layer, and naming another Project is refused.
- Main's delegation brief still carries the preferences and constraints relevant to the task.
- What Memory does not answer the agent returns to its requester as a blocking question in its result; it does not ask the user itself.

Why (ADR 0048): one flat result list mixed a Project's facts with the user's general preferences and gave no sign which was which, so agents applied Project facts globally or across Projects. Labelled layers and a stated precedence make the scope part of every answer.

- **Scope decides what recall finds, never the interface (ADR 0049).** Desktop, web and a linked Telegram chat are interfaces to the same harness. A run outside any Project finds all history; a run in a Project finds that Project's and general history and never another Project's, also when it reads a conversation by id. Every history result carries its `layer` (`project` with the Project's name, or `global`), like a Memory search, and so does every session from `rushdino session list|get`; `--project <id>` and `--global` filter the list. Which sessions a caller lists and opens at all, with their runs, is ADR 0064's rule, not recall's: general sessions are the operator's and Main's, and any other agent sees only its own Project's. Recall keeps the reach above, a background session's included (its own conversation is not one the operator's app reads from, so it recalls only itself). Knowledge follows the same layers (ADR 0052): inside a Project its own Documents and facts plus global facts, outside every Project's layer plus global facts. The only other limit is the audience: a shared Telegram group or an unlinked chat, read by other people, recalls only its own conversation.
- **A Telegram group reads only its own history (ADR 0050).** Its members are other people and see every reply, so a group turn has no tools. Its system prompt carries no memory files (`MEMORY.md`, daily notes, `USER.md`, `BOOTSTRAP.md`), no recalled Memory or knowledge-graph facts are injected, and the prompt tells the agent it does not know the owner's Memory, Projects or documents. A light second gate marks the group turn as shared, and Memory and Knowledge searches refuse inside a shared turn, so a search that reaches the turn still reads nothing. Group text may still feed the global knowledge graph and dreams as evidence (writing in, never reading out). The group also recalls its own history through an internal step, not a tool: before each group turn a lexical search of that group's conversation alone adds up to three short excerpts the context no longer carries, as an ephemeral message just before the user's message.

Why (ADR 0047): members of one workspace work for the same user, so splitting what they may remember only made teammates re-ask what Main already knew. Sharing covers recall (labelled, bounded excerpts), not the operator's sessions and runs themselves, which only Main and the operator list and open (ADR 0064).

Why (ADR 0050): a group reply is visible to everyone in the group, so whatever Memory or graph fact reached the group turn could be repeated to people who are not the owner, by a direct question or unprompted. Accepted cost: the group bot answers only from what was said in that group.

Why (ADR 0049): the reach used to hinge on the conversation's source being `desktop`, which also dropped the Project filter, so a run in one Project read every other Project's history unlabelled. Tying reach to scope keeps Project work inside its Project while the global scope still finds everything.

Why (ADR 0046): routing every question through Main cost a model turn and a tool per question, needed Jev to answer, and fit badly with team agents that drive RushDino through the CLI. Memory is the same for Main and the team, so reading it directly keeps one source. Rejected: keeping `ask_main` beside direct reads (two paths to one store). Accepted costs: interpretation is no longer centralized in Main, and dreams lose the routed questions as Observations; recurring needs show up only through the conversations themselves. Dreaming slice 9 (#320) drops the `main_questions` log instead of shipping `ask_main`.

Existing question-derived Observations keep their full source question for comprehension before
the log is dropped. Their content, provenance and source references stay unchanged; raw log rows
without an Observation are discarded. A missing source question leaves Guidance waiting for
more evidence: the stored Observation excerpt can be truncated or contain answer separators,
so it cannot safely reconstruct an episode.

## Dreaming applies with undo and asks for approval for what reaches everyone (ADR 0035, Dreaming, ADR 0004)

- The Dreamer applies changes itself, with a changelog entry and one-click undo, within one Project: Project Memory; tier changes; outdated marks; link repairs. It also applies global Memory the user stated in Main.
- Guidance changes and everything else that reaches everyone wait for approval: user preferences and global Memory the user did not state, AGENTS.md edits, and the high-risk changes in ADR 0004.
- An undo or rejection records a reason (wrong, unclear, not now) on the claim key and its Issue. They are not proposed again until two distinct root runs afterwards support them or the user states them.
- A pending proposal blocks its Issue and expires as "not now".
- Approvals are the only non-silent part of dreaming, batched into one notification per dream; the Learning page is the journal of changes, measured effects and pending approvals.

Why: Memory changes remain scoped and reversible; Guidance can express arbitrary actions, so reliably distinguishing a harmless instruction from an executable command requires review rather than a keyword heuristic.

## Guidance changes require approval (ADR 0068)

- New and changed Guidance is proposed for operator approval in every scope, including a Project. The comprehension and provenance checks still apply before a proposal; approval does not widen its target or permissions.
- Existing active Guidance remains active until explicitly changed or undone. Derived Memory retains its existing scope-based admission rules.
- Until comprehension and measurement can use the intended recipient's actual prompt and turns, new and changed Guidance is limited to global Main and Project-wide targets. Previously active items remain inspectable; unsupported pending changes cannot be approved and may be retired.

Why: arbitrary command names and shell syntax cannot be exhaustively identified by a command detector, and an unrecognized command in automatically applied Guidance could steer an agent without review.

## Review-only skill proposal pilot (ADR 0069)

- The Dreamer may propose a revision of the `handoff` skill from scoped user or system Observations explicitly naming it. The proposal records the source Observations, base hash, candidate, diff and rationale. It never writes the installed skill.
- An operator can inspect proposals and record acknowledgement or dismissal through `rushdino skill-proposal` or the dreams API. Acknowledgement checks that the base hash is still current and records review only; applying a revision remains a separate, deliberate action.
- The developer-only paired skill pilot runs isolated baseline and candidate homes and records the actual loaded skill hash. It does not change the model-only Trial contract or promote candidates.

Why: a bounded review-only pilot tests whether recurring evidence produces useful changes without giving a background model authority to rewrite shared instructions.

## The operator compares models in side-by-side Trials on copies of the workspace (ADR 0007)

- An Experiment is a name, the inputs the operator runs (typed, or a Suite's), and a list of models (a provider profile and one of its models). Only the operator, never the system on its own, runs an input; it runs once per model and repeat, each run a Trial in its own conversation, apart from the desktop conversation, through the normal ReAct loop, so tracing applies unchanged.
- Every Trial runs the current harness and only the model differs: the Trials of one input bind the Epoch current when they are queued, with Main's tool set, the installed skills and the live compaction settings. There are no per-Trial prompt, skill, tool or compaction overrides.
- Each Trial works on its own copy-on-write copy of the project, including uncommitted edits, and a temporary RushDino home seeded from the live one, which runs no scheduler. `bash` stays confined to the copy and home by the Seatbelt fence, with network denied. Each repeat gets a fresh copy. A workspace above 1 GiB or 20 000 manifested files (configurable) is refused, never partially copied; Git-ignored paths and `.git` are never applied, and the diff lists every excluded path the Trial changed.
- Tools that only touch the copy or the Trial home run for real, and skills are read from the live install as in Main. Delegation stays blocked, since it would run outside the Trial. What cannot be copied is blocked with a fixed "not available in a trial" result or a recorded fixture: external messaging, network writes, `git push`, processes that outlive a tool call, and requests for user input. A `rushdino` command never reaches the server; it gets a CLI fixture (ADR 0055).
- Network reads run for real but are cached per input, so every model and repeat sees the same response.
- Trial calls carry their Experiment and Trial ids and stop on the kill switch. The default is 3 repeats per input and model; results report, per model side by side, tokens, cost, latency, calls, failures, cache hit rate and the prompt breakdown, with mean and spread per input, each Trial's trace, diff and `rushdino` calls.
- A Trial changes nothing live. The operator may apply one Trial's file diff to the real workspace with a three-way merge that reports conflicts and never overwrites. Nothing ranks the models: there is no verdict, judge or promotion; what to change after a comparison the operator decides and changes by hand.
- Accepted limits: reads outside the copy, and tools the operator lets run for real, see the real machine; a process that escapes a tool call cannot be stopped, though its writes stay in the copy.

Why: past data shows where tokens go but cannot show how another model behaves on the same work; that needs the same input run with each model. Dreaming already improves prompts, Memory and Guidance, so Trials need no second improvement path: Variants with prompt, skill, tool and compaction overrides, a blind model judge, operator verdicts and promotion through the risk tiers were removed with nothing migrated beyond each Trial's model. This is neither replay (no past run is re-run, nothing runs on the real machine) nor a traffic split (live requests never reach a candidate model). Rejected: Trials in the real workspace one after another (earlier ones change what later ones see, and a bad model damages real files), blocking all file and shell tools (the work where most tokens go could not be compared), and a VM per Trial (too heavy per input).

## A Trial answers `rushdino` commands from CLI fixtures (ADR 0055)

- Agents drive RushDino through `rushdino ... --json` in `bash` (ADR 0045), so a Suite input, and a Trial request, carries `cli`: a list of CLI fixtures beside the tool `fixtures`. Each is `{"command": "rushdino <words>", "match": "args" | "prefix" | "exact", "stdout": <string or JSON>, "stderr": "...", "exitCode": 0, "expect": false, "times": n}`; only `command` is required. `--flag=value` compares as `--flag value`. `args` (the default) matches when the fixture's words appear in the call in order, with other words (`--json`, `--project <id>`) anywhere between; `prefix` when the call starts with them; `exact` when the words are the same. The first matching fixture answers; one with `times` answers that many calls and then falls through, so a retried command can get a different answer. A command that is not `rushdino` followed by plain words is refused at admission.
- Each Trial's home holds its fixtures, its call log and `bin/rushdino`. The Trial's `bash` answers a command that is one plain `rushdino` call itself, with or without a shell. Under Seatbelt the confined shell puts `bin/` first on `PATH`, sets `RUSHDINO_TRIAL_CLI` to the Trial's CLI directory and `RUSHDINO_HOME` to the Trial home, so a `rushdino` inside a pipe or script is the real binary in its trial mode, which answers from the same fixtures. The shim links to the CLI binary beside the server or on `PATH`; without one it refuses every call.
- A call no fixture matches fails closed: exit code 1 and a message naming the command, never a request to the server. The real binary cannot reach the server from a Trial even by absolute path with the variable unset: the Trial's Seatbelt profile denies network and reading the live home, so the CLI has neither the port nor the HMAC secret, and the Trial home has no `config.toml` or `credentials.toml`. Without Seatbelt, `bash` is blocked except for those plain calls.
- Every call is recorded with its words, the fixture that answered (or none) and its exit code. When the Trial ends, its record is kept on the Trial as `cli`: `calls`, and `missed`, the `expect` fixtures no call matched, so a Suite states "the agent ran `rushdino project spec draft`" as an expected fixture and its results show which models' Trials did. Matching and recording are one domain module (`experiments::cli_fixtures`); the `bash` tool and the CLI's trial mode are adapters over it (ADR 0053).

Why: skill evals lost their context when the per-domain tools they faked were removed, and a Trial must not let an agent's CLI call change the operator's workspace. Rejected: faking the HTTP server (every route's shape and authorization would need a stand-in, and a listener is reachable only by opening the network the Seatbelt profile closes), a shell-script shim that matches by itself (the rules would live outside the domain), and parsing every `bash` command (pipes and scripts cannot be answered without running them).
