# The operator runs side-by-side Trials on copies of the workspace

Status: accepted

## Context

Track A of #170 shows where tokens go and compares cohorts of past Spans, but past data cannot show that a model, prompt layer, skill set, tool set or compaction setting produces better or worse results. That needs the same input run against each candidate configuration. ADR 0004 rejected replaying past runs and splitting live traffic because agents act on the real machine and per-agent volume is low; any comparison has to avoid both problems.

## Decision

The operator, never the system on its own, runs a new input against two or more **Variants** side by side. Each run is a **Trial** in its own trial conversation that never reaches the desktop conversation, with the Variant's snapshot bound as its Epoch and the Variant's model, through the normal ReAct loop, so tracing and the prompt breakdown apply unchanged.

- **Copies, not the real machine.** Each Trial works on its own copy-on-write copy of the project (APFS clone, or a detached Git worktree that includes uncommitted edits) and its own temporary RushDino home seeded from the live one. File writes by tools and their child processes are confined to that copy and home by the Seatbelt policy qualified in #140. Repeats of an input get a fresh copy each.
- **What cannot be copied stays out.** Messaging, network writes, `git push`, external coding agents, and background processes that outlive a tool call (#141 is NO-GO) are blocked in a Trial: the tool returns a fixed "not available in a trial" result, or a recorded fixture when one is attached to the input.
- **Metered separately.** Trials are metered under their own `experiment` spend origin with its own daily cap, stay under the global cap, and stop on the kill switch.
- **No silent effect on the live configuration.** A Trial's result changes nothing live. There are two distinct ways to apply it:
  - **Apply the result** (#187): the operator applies the file diff of the Trial they prefer to the real workspace, with a three-way merge against the copy's base; conflicts are reported and never overwritten. This changes files only, not configuration.
  - **Apply the configuration** (#183): the operator promotes the winning Variant to the default configuration through ADR 0004's risk tiers and approval path. This changes configuration only, not project files.

## Why this is not what ADR 0004 rejected

- **Not replay.** Trials never re-run past runs, and never on the real machine: each forks one new input onto isolated copies, so side effects land in disposable copies and blocked tools.
- **Not a traffic split.** Live requests are never routed to a candidate; every Trial is started explicitly by the operator, and the operator's judgement stays the ground truth ADR 0004 requires.

## Considered Options

- **Run Trials directly in the real workspace, one after another**: rejected; earlier Trials change the state later ones see, and a bad Variant damages real files.
- **Block all file and shell tools in Trials**: rejected; coding and file work, where most tokens go, could not be compared.
- **Full VM or container per Trial**: rejected for now; heavy to provision per input, and the Seatbelt policy from #140 already confines file writes.

## Limits

- Only the copied workspace and the Trial home are isolated. Reads outside them, and any tool the operator allows to run for real, see the real machine.
- Seatbelt confines only child processes (`bash`); in-process tools stay inside the copy because they resolve paths against it. `plan` stays blocked, since its Plan nodes run through the live dispatcher and would not inherit the Trial's copy and home.
- With #141 NO-GO, the runtime cannot find or stop a descendant that escapes a tool call; it only offers no background execution, Seatbelt keeps such a process's writes inside the copy, and deleting the copy does not stop it.
- A single run is noisy; repeats per input and Variant are recommended, and results report mean and spread.
- Cost scales with the number of Variants times the number of repeats.

## Operator decisions

The operator delegated these choices on 2026-09-26; merging this ADR as `accepted` is the operator's acceptance of them.

1. **Tools that run for real in a Trial.** Everything that only touches the copy or the Trial home: `file_read`, `file_write`, `file_edit`, `glob_search`, `grep_search`, `bash` (confined, network denied), `memory_search`, `memory_write`, `knowledge_graph`, `conversation_history`, `plan`, `cron_list`, `cron_manage`, `session_manage` and `message`. The Trial home must run no scheduler (#180, #187), so stored cron jobs never fire. Tools that start or wake another agent turn (`delegate`, `spawn_agents`, `session_send`, and `agent_inbox` send) run only when that turn inherits the Trial's copy, home, origin and ids; otherwise they are blocked, since the inbox dispatcher runs receivers in the real workspace. Blocked with the trial result or a fixture: `coding_agent`, `image` (paid external generation), and `request_user_input`, because no operator answers inside a Trial.
2. **Network reads are allowed.** `web_search` and `web_fetch` run for real, but responses are cached per input: the first Trial to issue a query or URL records the response, and every identical request for that input, from any Variant or repeat, gets the same one. `web_fetch` summarisation is metered under the `experiment` origin. `bash` keeps no network access.
3. **Cap and repeats.** The `experiment` origin has its own daily cap in its own config section, defaulting to USD 5 for priced calls and 2 000 000 tokens for subscription or unpriced calls, and stays under the global caps. The default is 3 repeats per input and Variant, the minimum that gives a mean and a spread.
4. **Workspace size.** A workspace is copied only if its manifested content is at most 1 GiB and 20 000 files. Paths ignored by Git and the `.git` directory are left out of the manifest and never applied; the diff artifact lists every excluded path the Trial changed, so none is dropped silently. Above the limit the Trial is refused with `workspace_too_large` and the measured size, never partially copied; the operator can raise the limit in config.
5. **Blind model judge is allowed, advisory only.** On the operator's request, a judge model receives the outputs shuffled and unlabeled, never the Variant names or models, and uses a model none of the compared Variants use when one is available (otherwise the judgement is flagged). It is stored separately from the operator's verdict, metered under the `experiment` origin, and never picks the winner for #187 or #183; only the operator's verdict does.

## Consequences

- `CONTEXT.md` gains **Variant**, **Experiment** and **Trial**.
- TB-2 onward (#179–#184, #187) implements these decisions; changing one needs a new ADR revision.
- Every Span of a Trial carries its Experiment, Variant and Trial ids, so Track A's comparison and rollups can separate Trials from live work.
