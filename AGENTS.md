# Working in RushDino

- Choose the approach that fits the task and preserve unrelated edits. When delegating, check each subagent’s findings against the source and verify the integrated result yourself.
- When the user challenges your work, evaluate the feedback on its merits. If your reasoning still holds, defend it. If you’re unsure, investigate further. If you were wrong, acknowledge the specific mistake and correct it.
- If your chosen approach creates an obstacle causing you to stop or pause work, change your approach within the task scope and continue unless the user's instructions, an applicable policy, or a genuine technical dependency independently requires that condition.
- During ongoing work, aim to send a brief commentary update roughly every 60 seconds. Send the update at a natural time after the step you are working on. Then carry on with the task.

## Boundaries

- Never access `~/.rushdino`, real credentials or the OS Keychain. Use a disposable `RUSHDINO_HOME` and test fixtures.
- Ask before pushing, opening a pull request or modifying the issue tracker.
- Files in `crates/common/src/skills/` ship to product bots. They do not instruct contributors.

## Project conventions

- For product changes, consult the relevant [feature rules](docs/index.md), [architecture](docs/architecture.md) and [glossary](docs/glossary.md). Update the matching rules when behavior changes.
- For desktop UI, follow [the design system](DESIGN_RULES.md). Run desktop Cargo commands from `crates/desktop/`.
- For model changes, check [model selection](docs/features/models.md) and [prompt assembly](docs/features/context.md). Keep provider settings out of shared prompts. Preserve operator instructions, tool contracts and required output formats.
- When changing prompts, tool guidance or injected context, cross-check the Context Manager (`TurnContext::prepare` in [bootstrap.rs](crates/agent/src/engine/bootstrap.rs)). Keep each rule in one place. Inspect the assembled requests for Main and affected peers. Check that instructions appear once, agree with each other and keep the cache prefix stable across turns.

## Verification

While iterating, run relevant tests as needed. Before finishing a task, scope formatting, Clippy and tests to the affected code and its dependents. For focused checks, use `scripts/check.sh focus <crate-directory> [--lib] [test-substring]` or `scripts/check.sh focus scripts [test_module]`.

Run the default `scripts/check.sh` gate only before merging into `dev`. Reserve `scripts/check.sh full` for nightly checks. On macOS, `scripts/check-worktree.sh <branch>` checks a committed branch in a disposable worktree.

Before committing, run `cargo fmt --all` at the root and `cargo fmt` in `crates/desktop/`. Report what you verified and any remaining limits.
