# Working in RushDino

Choose the approach that fits the task and preserve unrelated edits. When delegating, check each subagent’s findings against the source and verify the integrated result yourself.

## Boundaries

- Never access `~/.rushdino`, real credentials or the OS Keychain. Use a disposable `RUSHDINO_HOME` and test fixtures.
- Ask before pushing, opening a pull request or modifying the issue tracker.
- Files in `crates/common/src/skills/` ship to product bots. They do not instruct contributors.

## Project conventions

- For product changes, consult the relevant [feature rules](docs/index.md), [architecture](docs/architecture.md) and [glossary](docs/glossary.md). Update the matching rules when behavior changes.
- For desktop UI, follow [the design system](DESIGN_RULES.md). Run desktop Cargo commands from `crates/desktop/`.
- For model changes, check [model selection](docs/features/models.md) and [prompt assembly](docs/features/context.md). Keep provider settings out of shared prompts. Preserve operator instructions, tool contracts and required output formats.

## Verification

Run `scripts/check.sh` before finishing and before merging into dev. It checks formatting, Clippy, repository rules and tests affected by changes since `origin/dev`. Use `scripts/check.sh full` for all tests. On macOS, `scripts/check-worktree.sh <branch>` checks a committed branch in a disposable worktree.

Before committing, run `cargo fmt --all` at the root and `cargo fmt` in `crates/desktop/`. Report what you verified and any remaining limits.
