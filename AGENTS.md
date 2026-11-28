# Repository instructions

These instructions are for you, a coding agent building RushDino. RushDino is a product that runs its own agents for the people who use it. Those agents are what you build, not who you are: their prompts, rules and skills are product code, and these instructions are yours.

## Docs

- The docs are the specification; the code is the memory of how it is implemented. When they disagree, the docs win unless the user changes them; report the mismatch.
- Everything is catalogued in [docs/docs.json](docs/docs.json). Start at [docs/index.md](docs/index.md) for the product and [docs/engineering/index.md](docs/engineering/index.md) for working on the repository.

## Feature steps

1. Read the feature page and the glossary terms it uses before building.
2. A change that alters, removes or weakens a documented rule needs the user's confirmation before any code.
3. Update the page first, then write the tests and run them to see them fail, then the code, then check the code against the page.
4. Sync the docs in the same commit before calling it done. Checklist: Docs in [coding standards](docs/coding-standards.md).

## Working rules

- Web app and local server first; touch `macos/` only when the task names it.
- Keep the change to what was asked. Report unrelated findings instead of fixing them.
- Routine restarts of local dev services are allowed; anything touching the operator's `~/.rushdino` data, credentials or Keychain is not.
- Before building a new Rust version or binary, check `du -sh target/`; if it is `≥ 10G` or `Cargo.lock` changed, run `scripts/prune-target.sh` first (clears old workspace builds and `incremental/` while keeping third-party crates). Prefer `scripts/dev-build.sh` for normal builds (auto-prunes 3+-day-old orphans via `scripts/prune-target.sh stale`), avoid routine `cargo clean`, and never run `scripts/prune-target.sh install` without approval. Details: [development](docs/engineering/development.md#dependencies-and-build-output).
- Ask the user before pushing, opening a PR or writing to the issue tracker.

## Conventions

- Rules live in domain functions; tools, CLI commands and routes only adapt. Tests are the smallest set that catches each failure mode, against real modules.
- Schema changes are new migrations only. Details: [coding standards](docs/coding-standards.md), [schema](docs/schema.md), [development](docs/engineering/development.md).

## Delegation

- The lead (the session the user talks to) hands code changes to Codex or Antigravity with `scripts/delegate.py`, with a brief that quotes the rules to keep. A worker does its brief and stops if it would have to change a documented rule.
- A worker's change is a draft until the lead has read every changed file and run the checks. Details: [coding delegation](docs/engineering/coding-delegation.md).

## Code review and verification

- Before calling work done, run the checks for the areas you changed (Verification in [coding standards](docs/coding-standards.md)) and review the full diff in a fresh pass for bugs, broken rules and leftover code.
- Security-sensitive changes (shell fence, auth, credentials, migrations, updater, CI workflows) also get a security review. Fix findings or state why they stay.
- Git: branch from `dev`, `<type>/<topic>` branches and `<type>(<scope>): <subject>` commits, PRs target `dev`.
