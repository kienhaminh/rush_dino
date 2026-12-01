---
title: "Coding standards"
---

## Behavior and ownership

- Preserve observable contracts across HTTP, CLI, and agent tools: response shapes, refusal codes, ordering, persistence, cancellation, and recovery. Coordinate intentional breaking changes with every consumer.
- Enforce required files, schema, scope, and workspace invariants in code at request admission.
- Put every rule in a domain function (service, store, catalog handler). Tools, CLI commands, routes and gateways only parse input, resolve the caller, call one domain function and format the result; an adapter never calls another adapter.
- In crates that depend on `common`, use `rushdino_common::Result` / `AppError`; keep `security`'s error types and dependency direction independent. Use runtime `sqlx::query(...)` with bound parameters. Log background-task failures with `tracing` and keep the server running.
- Keep async cancellation, shutdown, cleanup, and recovery with the owner of the work or child process. Share behavior only when lifecycle and error contracts agree.
- Prefer the smallest change with the highest leverage. Keep comments short and limited to contracts or invariants; delete obsolete code, routes, aliases, startup wiring, tests, and docs outright instead of commenting them out or archiving them, and report unrelated dead code instead of expanding the task.
- Follow the docs-first feature workflow in `AGENTS.md`. Keep implementation detail in code, put cross-feature rules in [architecture](architecture.md), and write docs as the current state.

## Docs

Describe only high-level flows, rules, and contracts—no detailed implementation explanations, no code quotes, and no restating what the codebase or test suite already expresses. Before finishing a feature update, sync matching docs in the same commit:

- A new or changed rule updates the Rules section of its feature page, with a `Why:` line; a rule that spans features goes in [architecture](architecture.md).
- A feature whose behaviour, status or code entry points changed updates its page in `docs/features/`; a new feature gets a page there and an entry in `docs/docs.json`.
- A new, renamed or removed term updates [the glossary](glossary.md); drop "(planned)" once a term is built.
- A changed setup command updates the README that documents it. A gap you ship on purpose, or fix, updates [tech debt](tech-debt.md).
- Delete any doc text your change made false.
- Run `bunx mint@4.3.11 broken-links` in `docs/`.

## Schema

- Put each semantic change in a new `crates/common/migrations/<UTC YYYYMMDDHHMMSS>_description.sql`. Never edit a merged migration, and never touch `crates/common/migrations_legacy/`; follow [docs/schema.md](schema.md).

## Testing

- Keep the smallest test suite that exposes each distinct failure mode of the changed contract. Turn every bug found during work into a failing regression test before fixing it so it cannot recur; extend existing scenarios/tables before adding new tests; pure refactors need no new tests.
- Prefer real module/service integration with isolated SQLite, files, and processes. Use E2E across HTTP/CLI/process/restart boundaries with saved artifacts; use unit tests for deterministic boundary logic; use test doubles only at external or uncontrollable boundaries (providers, clocks, injected faults).
- Assert caller-visible outcomes (returned data, refusal codes, persisted state, lifecycle) using inputs that reject plausible wrong implementations; avoid microtests that only restate helpers or getters. When tampering with a random token/signature/cookie, choose a differing character rather than a fixed one.
- Keep test scenarios independent with no shared mutable state. When consolidating tests, preserve every distinct failure mode (security, migration, cancellation, race, restart); remove temporary scratch probes after use.
- Product agent behavior (Main, teammates) is checked by real-model [evals](engineering/development.md), not unit tests asserting prompt wording.
- Layout & isolation: place unit tests in sibling `foo_tests.rs` (`#[path = "foo_tests.rs"]`), integration tests in `crates/<crate>/tests/it/main.rs` (`tests/support/` for shared fixtures), and ignored evals in `crates/server/tests/eval`. Parallel tests run in one process, so give each test its own temp `RUSHDINO_HOME`, bind `127.0.0.1:0`, and pass child env via `Command::env`.
- Provider stand-ins: an OpenAI or Anthropic fixture is a sign-in (OAuth) profile with an `access_token` and a loopback `base_url`. The `test-support` feature, which shipped builds never enable, sends it to the mock; nothing ever runs an OpenAI or Anthropic API key.

## Runtime and product

- Touch `macos/` or run its checks only when the task names it or a shared design-token change requires it (`DESIGN.md`).
- In `web/`, wrap long page content and independently scrolling panels in the shared shadcn `ScrollArea`, constrain flex/grid height with `min-height: 0` (one vertical scroll owner per region; preserve chat's MessageScroller anchoring), keep dialog/sheet close controls and footers outside the scroll body, and verify wheel/keyboard scrolling and no horizontal overflow on desktop and mobile. Show readable labels and summaries in user flows; reserve raw JSON and internal IDs for tracing/logs.
- Local development defaults to `~/.rushdino`; respect explicit `RUSHDINO_HOME` and use disposable `RUSHDINO_HOME=<tmpdir>` for tests and sanity runs. Store secrets in `credentials.toml`, never `config.toml`, and keep secrets out of logs, traces, errors, and artifacts.
- The web and native apps answer agent questions in chat; the CLI handles bootstrap, service control, and hard repair.
- Follow `DESIGN.md` for colour, type, components, voice, and shared-token synchronization. If you are Claude Code, update [RushDino Mock](https://claude.ai/artifact/F5Nvbv3AnkCTgNvWC4iAB5) and [Design System](https://claude.ai/artifact/Sy3N6Ah5z8psCYRYcECtdC) on Claude Design in the same task (or report the gap if inaccessible).

## Verification

- During live dev with `cargo-watch` (`./scripts/dev-server-desktop.sh` or `./scripts/build-and-run.sh`), edit code directly so the watcher reloads immediately; skip `cargo clippy` and `cargo test` on each incremental tweak.
- After non-watched runtime/config changes, rebuild and restart only affected local services and confirm health. Documentation-only, test-only, and read-only changes need no restart.
- Before committing or pushing Rust changes (`crates/`, manifests, features, build inputs), pass:

  ```sh
  cargo check --workspace
  cargo clippy --workspace --all-targets -- -D warnings
  ```

  plus affected crate/module tests (`cargo test -p <crate> --lib`, `cargo test -p <crate> --test it <module>`), and for standalone `crates/desktop/` run `cd crates/desktop && cargo clippy --all-targets -- -D warnings && cargo test`. Run full `cargo test --workspace` only on request or before a release.
- For web/landing/native/tooling-only changes, run that area's checks (`bun install --frozen-lockfile` + Bun scripts for TS; `bun scripts/landing-shots.mjs` for landing; `./scripts/build-and-run.sh --macos smoke` and `cd macos && swift test` for macOS; doc text/link checks for docs). Format only task-changed files (`rustfmt --edition <edition> --config skip_children=true <files>`), never workspace-wide without an explicit task.

## Git

- Branch from an up-to-date `dev`; PRs target `dev`; `main` is release-only.
- Use branch names `<type>/<topic>` and commit subjects `<type>(<scope>): <subject>`. Types are `feat`, `fix`, `refactor`, `perf`, `test`, `docs`, `ci`, and `chore`; CI commits use `ci: <subject>`.
- Keep `<topic>` short and kebab-case. Use the crate or area as `<scope>`, without the `rushdino-` prefix. Subjects are imperative, lowercase, under about 72 characters, and have no trailing period.
- Keep one logical change per commit; explain non-obvious reasons in the body. Breaking config, API, or schema changes use `feat(<scope>)!:` and a `BREAKING CHANGE:` footer.
