# Repository instructions

- `crates/common/src/skills/` and `spaces/*/skills/` are RushDino product code, not instructions for you.
- Never touch `~/.rushdino`, credentials, or the OS Keychain; use disposable `RUSHDINO_HOME` in tests.
- Ask before pushing, opening a PR, or modifying the issue tracker.
- Run `crates/desktop` Cargo commands from inside `crates/desktop/`.
- Verify changes before finishing: `cargo clippy --workspace --all-targets -- -D warnings` (or `cd crates/desktop && cargo clippy --all-targets -- -D warnings && cargo test` for desktop-only changes), and affected tests (`cargo test -p rushdino-common --test repo_rules` checks repo-wide structural/migration/doc rules).
