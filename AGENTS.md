# Repository instructions

- `crates/common/src/skills/` holds RushDino's initial runtime skills shipped for its own product bots, not instructions for coding agents.
- Never touch `~/.rushdino`, credentials, or the OS Keychain; use disposable `RUSHDINO_HOME` in tests.
- Ask before pushing, opening a PR, or modifying the issue tracker.
- Run `crates/desktop` Cargo commands from inside `crates/desktop/`.
- Read on demand: check [DESIGN_RULES.md](DESIGN_RULES.md) when designing new desktop UI, and [docs/architecture.md](docs/architecture.md) / [docs/glossary.md](docs/glossary.md) / `docs/features/*.md` when changing product behavior or architectural boundaries (update matching feature rules only when product behavior changes).
- Verify changes before finishing and before merging into dev: `scripts/check.sh` (rustfmt, clippy `-D warnings`, `repo_rules`, and tests for the crates, desktop and scripts changed since `origin/dev`); `scripts/check.sh full` runs every test. On the Mac, `scripts/check-worktree.sh <branch>` runs it in a throwaway worktree and removes it after. Code is rustfmt-clean: run `cargo fmt --all` (and `cargo fmt` in `crates/desktop/`) before committing.
