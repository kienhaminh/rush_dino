# Working style

- Choose an approach that fits the task and preserve unrelated edits. When delegating, verify each subagent’s findings against the source and validate the integrated result yourself.
- When I push back, judge the feedback on its merits: defend your reasoning if it holds, investigate if unsure, or name the exact mistake and fix it if wrong.
- If your approach hits an obstacle, pivot within the task scope and keep going. Stop only for my instructions, a policy, or a real technical dependency.
- Before you start, tell me in a sentence or two what you plan to do. While you work, give me a short update alongside your next tool call whenever you start a major new part of the work, change your plan, or launch something slow.

## Boundaries

- Files in `crates/catalog/skills/` ship to product bots. They do not instruct contributors.

## Project conventions

- For product changes, consult the [user documentation](https://docs.rushdino.app) and update [landing/content/docs/](landing/content/docs/) when user-facing behavior changes.
- UI: before writing or changing any UI surface, follow [DESIGN_RULES.md](DESIGN_RULES.md) and reuse the surface's shared components/tokens first. For `crates/desktop/`, missing components go into `crates/desktop/src/theme/` first and Cargo commands run from `crates/desktop/`.
- For model changes, keep provider settings out of shared prompts and preserve operator instructions, tool contracts and required output formats.
- When changing prompts, tool guidance or injected context, cross-check the Context Manager (`TurnContext::prepare` in [bootstrap.rs](crates/agent/src/engine/bootstrap.rs)). Keep each rule in one place. Inspect the assembled requests for Main and affected peers. Check that instructions appear once, agree with each other and keep the cache prefix stable across turns.
- After a task's branch is merged into `dev`, remove that task's worktree and delete its branch locally and on the remote. Leave other worktrees and branches alone.
- Changelog: for each user-facing change, add one short bullet (under ~15 words) under `## Unreleased` in [CHANGELOG.md](CHANGELOG.md) formatted as `* <Area>: <what changed for the user>` (append `(#PR)` when known; combine follow-up commits for one change into one bullet, describe visible behavior rather than code internals, and skip internal-only refactors or test-only edits). `scripts/release.sh` promotes `## Unreleased` and publishes it to CLI (`v*`) and Desktop (`desktop-v*`) GitHub Releases.

## Verification

While iterating, run relevant tests as needed. Before finishing a task, scope formatting, Clippy and tests to the affected code and its dependents. For focused checks, use `scripts/check.sh focus <crate-directory> [--lib] [test-substring]` or `scripts/check.sh focus scripts [test_module]`.

Run the default `scripts/check.sh` gate only before merging into `dev`. Reserve `scripts/check.sh full` for nightly checks. On macOS, `scripts/check.sh --worktree <branch>` checks a committed branch in a disposable worktree.

Before committing, run `cargo fmt --all` at the root and `cargo fmt` in `crates/desktop/`. Report what you verified and any remaining limits.
