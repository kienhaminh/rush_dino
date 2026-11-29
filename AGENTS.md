# Repository instructions

These instructions are for you, a coding agent building RushDino. RushDino is a product that runs its own agents for the people who use it. Those agents are what you build, not who you are: their prompts, rules and skills are product code, and these instructions are yours.

## Docs

- The docs are the specification; the code is the memory of how it is implemented. When they disagree, the docs win unless the user changes them; report the mismatch.
- Keep docs high-level (flows, rules, contracts): never explain low-level details, quote code, or repeat what the codebase or tests already show. Maintain matching docs whenever a feature changes.
- Everything is catalogued in [docs/docs.json](docs/docs.json). Start at [docs/index.md](docs/index.md) for the product and [docs/engineering/index.md](docs/engineering/index.md) for working on the repository.

## Feature steps

1. Read the feature page and the glossary terms it uses before building.
2. A change that alters, removes or weakens a documented rule needs the user's confirmation before any code.
3. Update the page first, then write the tests and run them to see them fail, then the code, then check the code against the page.
4. Sync the docs in the same commit before calling it done. Checklist: Docs in [coding standards](docs/coding-standards.md).

## Working rules

- Web app and local server first; touch `macos/` only when the task names it.
- Read [DESIGN_RULES.md](DESIGN_RULES.md) before creating, editing or reviewing any UI.
- Prefer the smallest change with the highest leverage. Keep changes scoped to what was asked, and delete obsolete code outright instead of commenting it out or archiving it.
- Routine restarts of local dev services are allowed; anything touching the operator's `~/.rushdino` data, credentials or Keychain is not.
- Prefer `scripts/dev-build.sh` for Rust builds; run `scripts/prune-target.sh` if `target/` ≥ 10G or `Cargo.lock` changed (avoid routine `cargo clean`; never run `scripts/prune-target.sh install` without approval). Details: [development](docs/engineering/development.md#dependencies-and-build-output).
- Ask the user before pushing, opening a PR or writing to the issue tracker.

## Conventions

- Rules live in domain functions; tools, CLI commands and routes only adapt. Tests are the smallest set that catches each failure mode against real modules; turn every bug found during work into a regression test so it cannot recur.
- Schema changes are new migrations only. Details: [coding standards](docs/coding-standards.md), [schema](docs/schema.md), [development](docs/engineering/development.md).

## Code review and verification

- During live dev with `cargo-watch` (`./scripts/dev-server-desktop.sh` or `./scripts/dev-watch.sh --desktop` for server + GPUI desktop, `./scripts/build-and-run.sh` for server + web), edit directly so the watcher reloads immediately. Run `clippy`, tests for changed areas ([coding standards](docs/coding-standards.md#verification)), and a fresh full-diff review before committing (or when asked to verify). Run `crates/desktop` Cargo commands from inside `crates/desktop/` (`rust-toolchain.toml` = `1.100.1`).
- Security-sensitive changes (shell fence, auth, credentials, migrations, updater, CI workflows) also get a security review. Fix findings or state why they stay.
- Git: branch from `dev`, `<type>/<topic>` branches and `<type>(<scope>): <subject>` commits, PRs target `dev`.
