---
title: "Coding standards"
---

## Behavior and ownership

- Preserve observable contracts across HTTP, CLI, and agent tools: response shapes, refusal codes, ordering, persistence, cancellation, and recovery. Coordinate intentional breaking changes with every consumer.
- Enforce required files, schema, scope, and workspace invariants in code at request admission.
- Put every rule in a domain function (service, store, catalog handler). Tools, CLI commands, routes and gateways only parse input, resolve the caller, call one domain function and format the result; an adapter never calls another adapter.
- In crates that depend on `common`, use `rushdino_common::Result` / `AppError`; keep `security`'s error types and dependency direction independent. Use runtime `sqlx::query(...)` with bound parameters. Log background-task failures with `tracing` and keep the server running.
- Keep async cancellation, shutdown, cleanup, and recovery with the owner of the work or child process. Share behavior only when lifecycle and error contracts agree.
- Keep comments short and limited to contracts or invariants. Put rationale in the feature page or the commit. Remove code made obsolete by the requested change, including a removed feature's routes, aliases, startup wiring, tests and docs; report unrelated dead-code findings instead of expanding the task.
- Docs are the specification; code is the implementation. A feature page in `docs/features/` states the business behaviour, its rules with a `Why:` for each, whether it is built and where its code starts. Features follow their page: read it before building, change the page first, then write the tests and see them fail, then the code, and check the result against the page. A change that alters, removes or weakens an existing rule needs the user's explicit confirmation before any code is written; sync the docs in the same commit when the work is done. When code and page disagree, the code is wrong unless the operator changes the page; report the mismatch. Implementation detail (types, call order, SQL, file layout) stays in the code. Rules that span features go in [architecture](architecture.md). Write docs as the current state, with no notes about removed features or earlier logic.

## Docs

Before finishing, sync the docs with what you changed, in the same commit:

- A new or changed rule updates the Rules section of its feature page, with a `Why:` line; a rule that spans features goes in [architecture](architecture.md).
- A feature whose behaviour, status or code entry points changed updates its page in `docs/features/`; a new feature gets a page there and an entry in `docs/docs.json`.
- A new, renamed or removed term updates [the glossary](glossary.md); drop "(planned)" once a term is built.
- A changed setup command updates the README that documents it. A gap you ship on purpose, or fix, updates [tech debt](tech-debt.md).
- Delete any doc text your change made false.
- Run `bunx mint@4.3.11 broken-links` in `docs/`.

## Schema

- Put each semantic change in a new `crates/common/migrations/<UTC YYYYMMDDHHMMSS>_description.sql`. Never edit a merged migration, and never touch `crates/common/migrations_legacy/`; follow [docs/schema.md](schema.md).

## Testing

- Keep the smallest test suite that detects the changed behavior's distinct failure modes, not the fewest test functions or the highest line-coverage percentage. Exercise cooperating modules through their public contract; adding a module or helper does not require a new test file or one test per function.
- Before adding a test, read the existing tests of the owning contract and its callers. Identify the missing failure mode and extend an existing scenario or table when it can expose that failure without unrelated setup or ordering dependencies. Add a separate test only for a distinct contract or independently isolated failure mode; if existing tests already detect the change's plausible regressions, run them without adding duplicates. Behavior-preserving refactors normally need no new tests.
- Prefer real module/service integration with isolated SQLite, files and processes over mocked internal collaborators. Use E2E for behavior crossing HTTP/CLI, process, persistence or recovery boundaries that a lower-level test cannot establish; save a verifiable, repeatable artifact for each E2E run. Use focused unit tests for deterministic rules whose boundary cases are hard to reach through integration. Write new unit tests before their implementation; for a bug fix, observe the regression fail on the broken code and pass with the fix.
- Assert caller-visible results: returned data, refusal codes, persisted state, rendered interactions or lifecycle outcomes. Avoid microtests that only restate a helper, getter, default, private formatting or forwarding call. A short test is warranted when it catches an otherwise uncovered contract, such as explicit null versus a missing wire key. Derive expected values independently, not by reusing the implementation or only round-tripping its output.
- Use test doubles only at an external or uncontrollable boundary, such as a provider, clock or injected fault. Keep the module under test and its internal collaborators real; assert outcomes rather than mock call counts, private call order or expectations that merely repeat the implementation. Test protocol requests when their shape is the external contract.
- For each new or expanded case, name the plausible wrong implementation it must reject and choose inputs where the results differ: asymmetric values, both sides of a boundary, failure and recovery where relevant. Assert the result, not just that nothing crashed. A tampered random value (token, signature, cookie) must differ from the original: replace a character with one chosen to differ, never a fixed one.
- Reuse setup within one coherent scenario or labelled table, not across mutable state owned by independent tests. Before removing or merging tests, account for each distinct failure mode and its surviving assertion; retain security, migration, cancellation, race and restart boundaries. Do not turn unrelated scenarios into one long test, weaken assertions, or add skips to reduce runtime. Fewer test declarations alone do not prove preserved coverage or a speedup.
- Separate exploratory validation from permanent regression tests: remove scratch probes after use and keep only cases that protect a caller-visible contract and survive internal refactoring. A change limited to the product agents' prompts or behaviour (Main, teammates) writes and runs no unit tests; the product's [evals](engineering/development.md) check that behaviour.
- Put Rust unit tests in sibling `foo_tests.rs` files wired from `foo.rs` with `#[cfg(test)]` and `#[path = "foo_tests.rs"]`. Register integration modules in `crates/<crate>/tests/it/main.rs`; use `tests/support/` for shared fixtures. Real-model evals are the exception: they live in the ignored `crates/server/tests/eval` target.
- Test modules run in parallel in one process. Give each test its own temporary state and `RUSHDINO_HOME`, bind listeners to `127.0.0.1:0`, and pass child environment with `Command::env` rather than setting process-wide variables.

## Runtime and product

- The web app (`web/`) and local server (`crates/`) come first. Touch `macos/` or run its checks only when the task names it or a shared design-token change requires it ([design system](design.md)).
- In the web app, wrap long page content and independently scrolling panels in the shared shadcn `ScrollArea`. Constrain flex/grid height with `min-height: 0` and give each content region one vertical scroll owner; avoid nested native page scrollbars. Preserve chat's ScrollArea-backed MessageScroller anchoring. Verify wheel/keyboard scrolling, reachable bottom content, and no horizontal page overflow on desktop and mobile.
- Keep dialog/sheet close controls and action footers outside their scrolling body, and verify them on short mobile viewports. Present readable labels, summaries and form controls in ordinary user flows; reserve raw JSON, internal identifiers and diagnostic payloads for tracing or logs.

- Local development defaults to `~/.rushdino` to reuse the operator's config, providers and data; respect an explicit `RUSHDINO_HOME`. Use a disposable `RUSHDINO_HOME=<tmpdir>` for tests and isolated sanity runs. Store secrets in `credentials.toml`, never `config.toml`; keep secrets out of logs, traces, errors, and evidence artifacts.
- The web and macOS apps answer agent questions in chat. The CLI handles bootstrap, service control, and hard repair.
- If you are Claude Code, every UI change updates the [RushDino Mock](https://claude.ai/artifact/F5Nvbv3AnkCTgNvWC4iAB5) canvas on Claude Design in the same task, including affected screens, interactions, and states; shared parts live in the [Design System](https://claude.ai/artifact/Sy3N6Ah5z8psCYRYcECtdC).
- Follow [the design system](design.md) for colour, type, components, voice and shared-token synchronization. If a required external design artifact cannot be accessed, report that remaining step rather than claiming synchronization is complete.

## Verification

- After changes to runtime code, configuration or build inputs, rebuild and restart only the affected local development services and confirm they are healthy. The user has authorized these routine local restarts. Documentation-only and test-only changes need no restart.
- For changes to Rust source/tests, Cargo manifests/features or Rust build inputs, these must pass before calling work done and before pushing those changes:

  ```sh
  cargo check --workspace
  cargo clippy --workspace --all-targets -- -D warnings
  ```

  plus the tests of what the change touches: the affected crates' unit tests and the integration test modules for the changed area (`cargo test -p <crate> --lib`, `cargo test -p <crate> --test it <module>`).
- For web, landing, native or tooling-only changes, run that area's checks; add Rust checks when the change also affects a Rust contract or build input. For documentation-only changes, verify the changed text, links and any changed commands; no build or test suite is required unless executable behavior or configuration also changes. Read-only audits do not require builds or service restarts.
- Run the full `cargo test --workspace` only when the user asks, or before a release.
- Run focused checks while iterating. Format or auto-fix only files changed for this task; use check-only commands for wider verification. For Rust, use `rustfmt --edition <crate-edition> --config skip_children=true <files>` with each crate's edition. Review generated and formatted diffs, retaining only task-related changes and preserving pre-existing edits. Package/workspace-wide formatting or auto-fixing requires an explicit task.
- For macOS verification, use `./scripts/build-and-run.sh --macos smoke` and `cd macos && swift test`; release/notarization requires an explicit request, not routine verification. For TypeScript workspaces, use Bun and the committed `bun.lock` with `bun install --frozen-lockfile`. For landing, use `landing/package.json`; capture screenshots with `bun scripts/landing-shots.mjs`.

## Git

- Branch from an up-to-date `dev`; PRs target `dev`; `main` is release-only.
- Use branch names `<type>/<topic>` and commit subjects `<type>(<scope>): <subject>`. Types are `feat`, `fix`, `refactor`, `perf`, `test`, `docs`, `ci`, and `chore`; CI commits use `ci: <subject>`.
- Keep `<topic>` short and kebab-case. Use the crate or area as `<scope>`, without the `rushdino-` prefix. Subjects are imperative, lowercase, under about 72 characters, and have no trailing period.
- Keep one logical change per commit; explain non-obvious reasons in the body. Breaking config, API, or schema changes use `feat(<scope>)!:` and a `BREAKING CHANGE:` footer.
