---
name: rust-review
description: >-
  Use for Rust lint triage and reviews of files, crates, commits, diffs and pull
  requests in RushDino. Prioritize concrete regressions, async correctness,
  unsafe code and API compatibility. Give evidence, locations and minimal fixes.
license: MIT
metadata:
  upstream: morganlinton/BeautifulRust
  revision: "355776404b0a115df476401f86e3cbe2bc9cd15d"
---

# Reviewing Rust in RushDino

Review the requested scope. Leave files unchanged unless the user also
requests fixes. Use the [repository conventions](../../../AGENTS.md) and
consult [rust-best-practices](../rust-best-practices/SKILL.md) for individual
rules when needed.

## Establish the contract

1. Identify the requested base and head, or the exact files and local changes.
   Separate staged, unstaged and untracked work when relevant. For a diff,
   report issues introduced by the change and trace their consequences into
   callers and dependents. Keep unrelated findings out of the review.
2. Read the manifest, affected callers, tests and documented intent. Determine
   whether the code is an application, a shared contract or an external API.
   Check the relevant edition, target, feature flags and platform guards.
3. Use the focused checks from `AGENTS.md` when permitted and useful. Respect
   explicit read-only or no-execution constraints. Avoid automatic fixes,
   broad formatting and unrelated workspace checks. A review can proceed
   from source when execution is unavailable.

## Triage lint results

Compare the same packages, targets, features and platform before and after.
Separate production sites from tests and examples. Deduplicate diagnostics by
lint and source span, including the column when two blocks share a line.

Treat `clippy::unwrap_used` as an optional review aid. To locate candidates,
run `cargo clippy --locked --no-deps -p <package> -- -W clippy::unwrap_used`
in the affected workspace. Add `--all-targets` before `--` to include tests and examples.
Keep this lint out of the shared [CI checks](../../../scripts/clippy.sh).

- For `unwrap`, trace the value to its producer and through every guard. Can
  malformed input, a cancelled operation or a previous panic reach this site?
  Group justified uses by the invariant that protects them.
- For `unsafe`, check the claimed preconditions against the actual binding and
  caller, including failure and teardown. Distinguish a missing explanation
  from a broken guarantee. Flag any assumption you could not verify.

## Look for failures in priority order

- **Correctness.** Trace a concrete input through parsing, conversions, indexing,
  arithmetic and storage. Look for reachable panics, silent truncation, lost
  updates and nondeterministic iteration that changes an observable result.
  Check agreement between `Eq`, `Hash`, `Ord` and `PartialOrd`.
- **Ownership and soundness.** Check the lifetime of references and callbacks,
  handle ownership, ABI, thread affinity and cleanup on early returns. Trace
  the lifetime of data passed to foreign code past the call that supplied it.
- **Concurrency.** Trace a wait, a cancellation and a retry. Check locks across
  `.await`, callbacks under locks, dropped receivers, stale results, leaked
  tasks and blocking work on the UI or async runtime. Account for intentional
  synchronization before suggesting a narrower critical section.
- **Errors and protocol changes.** Check source chains, retryability, redaction
  and response mapping. Compare old and new payloads at both ends of RPC,
  tool calls and persisted formats. Check what existing clients can decode.
- **API design and cost.** Look for unnecessary ownership, large repeated
  clones, ambiguous flags and weakened invariants. Check call sites for real
  costs. Apply library conventions proportionately to internal types, GPUI
  callbacks and serialized data.
- **Tests.** Find the smallest case that fails before the suggested fix.
  Check whether existing tests actually exercise the affected code path.
  Separate absent coverage from demonstrated runtime failures.

## Report verified findings

Try to disprove each finding using the surrounding guards, caller guarantees,
tests and intended behavior. Respect a user-specified review format. Otherwise
lead with findings ordered by severity.

| Priority | Evidence |
| --- | --- |
| Must fix | Reachable regression, unsoundness, data loss or broken contract |
| Should fix | Concrete reliability, maintainability or performance cost |
| Consider | Optional improvement with a clear trade-off |

Give each finding a precise `file:line`, trigger, consequence, supporting
rule or contract, and the smallest fix. Cite the actual lint, local test,
documented invariant or [API guideline](../rust-best-practices/references/rust-api-guidelines.md)
when applicable. Show a short patch if it clarifies the repair. Group repeated
symptoms by cause. Avoid speculative findings and mechanical style quotas.

If no actionable issue remains, say so. Close with checks performed and
untested risks. Mention existing safeguards worth preserving when relevant.
