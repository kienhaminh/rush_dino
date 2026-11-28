---
title: "Coding delegation"
---

This page is about building RushDino, not about the product's own delegation from Main to teammates ([Team](../features/team.md)). How the lead hands coding to the two command-line coding agents on the host, Codex (`codex`) and Antigravity (`agy`), through `scripts/delegate.py`. Commands run from the repository root.

## Roles

- **Lead**: the session the user is talking to. It plans, writes the brief, launches workers, reads every changed file, runs the checks, and reports.
- **Worker**: a session started by `scripts/delegate.py`. It does the task in its brief directly. Both programs load `AGENTS.md`, so the brief carries only the task; the launcher prepends the line that marks the session as a worker.

A worker's change is a **draft** until the lead has read it and seen the checks pass.

## Steps

1. **Read quota.** `python3 scripts/delegate.py quota` prints the share of the Codex weekly allowance used and its reset time. Antigravity has no offline reading; exhaustion shows as `STATUS: QUOTA` on a run. Done when the [routing](#routing) rules name a tool.
2. **Record the baseline.** Save `git status --short` to a scratch file; the working tree usually carries the user's uncommitted work and workers share it. Done when a later change can be told apart from what was already there.
3. **Write the brief** to a scratch file, in English. Done when someone holding only the repository and the brief could finish the task. It states:
   - the goal and the caller-visible result;
   - the exact files the worker may create or change, tests included, with everything else read-only;
   - the commands that prove the work, in the [sandbox form](#what-the-codex-sandbox-allows);
   - "Leave commits, pushes, branches and new dependencies to the lead. End with the changed files and every command you ran with its result."
4. **Launch** in the background and continue with independent work:

   ```sh
   python3 scripts/delegate.py run --tool codex --tier standard --mode write --brief <brief-file>
   ```

   `--mode plan` is read-only and serves planning, review and diagnosis. Codex's own sandbox cannot start inside RushDino's write fence, so in a bot's shell with Sandbox on `delegate.py` stops before launching Codex and says to turn Sandbox off ([Safety](../features/safety.md#security-levels)). Done when the output has a `STATUS:` line.
5. **Verify.** Done when every item holds:
   - `git status --short` differs from the baseline only inside the brief's file list;
   - every modified file's `git diff` is read and every new file opened (`git diff` hides untracked files);
   - the lead itself ran the checks that [the coding standards](../coding-standards.md) Verification requires for the files changed. A worker's test claims are leads.
6. **Correct or take over.** Send one concrete correction (failing output, `file:line`) to the same session with `--resume <SESSION_ID>`. After two rounds failing the same check, the lead finishes the change and says so in the report.

## Routing

Tiers live in `TIERS` at the top of `scripts/delegate.py`. Check `codex debug models` and `agy models` before changing them.

| Work | Tier | Codex | Antigravity |
|---|---|---|---|
| Mechanical edits, renames, test scaffolding, read-only search | `fast` | GPT-6.2 Sol, low effort | Gemini 4 Hydrogen, low |
| A bounded feature or bug fix in known files | `standard` | GPT-6.2 Sol, high | Gemini 4 Hydrogen, high |
| Cross-crate design, hard debugging, security, sandbox or migration code | `hard` | GPT-6.2 Astra, high | Gemini 4 Hydrogen, extra high |

- Codex is the default writer. At 85 percent or more of the weekly allowance used, keep Codex for `hard` work and send the rest to Antigravity.
- A second opinion on a worker's change comes from the other tool in `--mode plan`; its findings are leads until the lead confirms them in the code.
- `STATUS: QUOTA` (exit code 4): compare `git status --short` with the baseline, since partial edits may remain, then rerun the brief with the other tool at the same tier. When both return `QUOTA`, the lead writes the change and says so.

The table is a starting policy from each vendor's model descriptions, not a measurement on this repository. Record a tier change here with the observation that prompted it. `QUOTA` is recognised from provider error text and has not been observed on an exhausted account; on `STATUS: ERROR`, read the `ERROR:` text before retrying.

## Parallel workers

Workers in one checkout share `target/` and queue on Cargo's build lock, and their edits can collide. Run two writers at once only with disjoint file lists, and give the second its own worktree (`--cd <worktree path>`) when both build Rust. Worktree creation and the two-worktree limit: [development.md](development.md).

## What the Codex sandbox allows

Observed on 20 November 2026 with Codex 0.166.0 in `--mode write`:

- **No network.** Cargo cannot download crates. The lead runs `cargo fetch --locked` before launching whenever `Cargo.lock` changed.
- **`sccache` is refused** (`sccache: error: Operation not permitted`). Briefs give every Cargo command as `RUSTC_WRAPPER="" cargo <command> --offline`; in that form a worker's `cargo check -p <crate>` recompiled a touched crate and passed.
- **No loopback bind.** Integration tests that start a server or bind `127.0.0.1:0`, dev servers and health checks fail inside the sandbox; the lead runs them.
- **Writes stop at the checkout.** `~/.cargo` is read-only unless the run passes `--add-dir ~/.cargo`.
- Unverified here: Codex documents `.git/`, `.codex/` and `.agents/` as read-only inside the checkout. For a change there, ask for a script or patch, read it, and apply it as the lead.

Antigravity's `accept-edits` mode wrote outside the checkout, bound loopback and reached the network in the same probe: the file list in the brief is its only fence, so step 5 carries the whole check there. Its Cargo commands need neither `--offline` nor the `RUSTC_WRAPPER` override.

## Lead-only work

- Briefs, plans, and feature-page or glossary text that records a rule the lead decided.
- A change so small that the brief would be longer than the diff.
- Restarting and health-checking local services, real-model evals, the Claude Design mock sync, and anything touching `~/.rushdino` or the Keychain.
- Dependency changes (`cargo hakari`, lockfiles) and every git write.

## Guardrails

- Launch workers through `scripts/delegate.py` only. It sets the sandbox on every call, which overrides the wider defaults in the host's `~/.codex/config.toml`.
- Resume only by the `SESSION_ID` a run printed; "most recent" may be the user's own interactive session.
- Model, effort and sandbox are per-call arguments. `~/.codex/`, `~/.gemini/` and `~/.claude/` belong to the user.
- Repo code-review skills follow `docs/engineering/cross-model.json`, independent of this page.
