# Working style

- Choose an approach that fits the task and preserve unrelated edits. When delegating, verify each subagent’s findings against the source and validate the integrated result yourself.
- When I push back, judge the feedback on its merits: defend your reasoning if it holds, investigate if unsure, or name the exact mistake and fix it if wrong.
- If your approach hits an obstacle, pivot within the task scope and keep going. Stop only for my instructions, a policy, or a real technical dependency.
- On long runs, send a brief progress update roughly every 60 seconds at a natural break, then continue.
- 
## Boundaries

- Files in `crates/catalog/skills/` ship to product bots. They do not instruct contributors.

## Project conventions

- For product changes, consult the [user documentation](https://docs.rushdino.app) and update [landing/content/docs/](landing/content/docs/) when user-facing behavior changes.
- UI: before writing or changing any UI surface, follow [DESIGN_RULES.md](DESIGN_RULES.md) and reuse the surface's shared components/tokens first. For `crates/desktop/`, missing components go into `crates/desktop/src/theme/` first and Cargo commands run from `crates/desktop/`.
- For model changes, keep provider settings out of shared prompts and preserve operator instructions, tool contracts and required output formats.
- When changing prompts, tool guidance or injected context, cross-check the Context Manager (`TurnContext::prepare` in [bootstrap.rs](crates/agent/src/engine/bootstrap.rs)). Keep each rule in one place. Inspect the assembled requests for Main and affected peers. Check that instructions appear once, agree with each other and keep the cache prefix stable across turns.
- Delete working tree and regarding branchs on both remote and local.

## Verification

While iterating, run relevant tests as needed. Before finishing a task, scope formatting, Clippy and tests to the affected code and its dependents. For focused checks, use `scripts/check.sh focus <crate-directory> [--lib] [test-substring]` or `scripts/check.sh focus scripts [test_module]`.

Run the default `scripts/check.sh` gate only before merging into `dev`. Reserve `scripts/check.sh full` for nightly checks. On macOS, `scripts/check.sh --worktree <branch>` checks a committed branch in a disposable worktree.

Before committing, run `cargo fmt --all` at the root and `cargo fmt` in `crates/desktop/`. Report what you verified and any remaining limits.
