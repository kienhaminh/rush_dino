# The operator runs side-by-side Trials on copies of the workspace

Status: proposed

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
- Seatbelt confinement exists only as the #140 validation harness; production wiring is part of #187, and Trials cannot run until it lands.
- With #141 NO-GO, the runtime cannot find or stop a descendant that escapes a tool call; it only offers no background execution, Seatbelt keeps such a process's writes inside the copy, and deleting the copy does not stop it.
- A single run is noisy; repeats per input and Variant are recommended, and results report mean and spread.
- Cost scales with the number of Variants times the number of repeats.

## Open questions for the operator

Record the answers here before the status changes to `accepted`.

1. Which non-file tools may run for real in a Trial, beyond file tools, `bash` inside the copy, and memory writes to the Trial home?
2. Are network reads (web search, `web_fetch`) allowed in a Trial, or blocked or answered from fixtures?
3. The default daily cap for the `experiment` origin, and the default repeat count per input and Variant.
4. The maximum workspace size to copy for a Trial, and what happens above it (refuse, or ask the operator).
5. May a model act as a blind judge (outputs shuffled and unlabeled), stored separately from the operator's verdict?

## Consequences

- `CONTEXT.md` gains **Variant**, **Experiment** and **Trial**.
- TB-2 onward (#179–#184, #187) is not implemented until this ADR is accepted.
- Every Span of a Trial carries its Experiment, Variant and Trial ids, so Track A's comparison and rollups can separate Trials from live work.
