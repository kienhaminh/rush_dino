# Repository instructions

- `crates/common/src/skills/` and `spaces/*/skills/` are RushDino's initial runtime skills shipped for its own product bots, not instructions for coding agents.
- Never touch `~/.rushdino`, credentials, or the OS Keychain; use disposable `RUSHDINO_HOME` in tests.
- Ask before pushing, opening a PR, or modifying the issue tracker.
- Run `crates/desktop` Cargo commands from inside `crates/desktop/`.
- Read on demand: check [DESIGN_RULES.md](DESIGN_RULES.md) when designing new desktop UI, and [docs/architecture.md](docs/architecture.md) / [docs/glossary.md](docs/glossary.md) / `docs/features/*.md` when changing product behavior or architectural boundaries (update matching feature rules only when product behavior changes).
- Verify changes before finishing: `cargo clippy --workspace --all-targets -- -D warnings` (or `cd crates/desktop && cargo clippy --all-targets -- -D warnings && cargo test` for desktop-only changes), and affected tests (`cargo test -p rushdino-common --test repo_rules` checks repo-wide structural, migration, and doc-link rules).
