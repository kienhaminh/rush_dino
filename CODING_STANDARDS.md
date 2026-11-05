# Coding and test standards

## Behavior and ownership

- Preserve observable contracts across HTTP, CLI, and agent tools: response shapes, refusal codes, ordering, persistence, cancellation, and recovery. Coordinate intentional breaking changes with every consumer.
- Enforce required files, schema, scope, and workspace invariants in code at request admission.
- Put every rule in a domain function (service, store, catalog handler). Tools, CLI commands, routes and gateways only parse input, resolve the caller, call one domain function and format the result; an adapter never calls another adapter (ADR 0053).
- In crates that depend on `common`, use `rushdino_common::Result` / `AppError`; keep `security`'s error types and dependency direction independent. Use runtime `sqlx::query(...)` with bound parameters. Log background-task failures with `tracing` and keep the server running.
- Keep async cancellation, shutdown, cleanup, and recovery with the owner of the work or child process. Share behavior only when lifecycle and error contracts agree.
- Keep comments short and limited to contracts or invariants. Put rationale in a commit or ADR. Remove dead code found in the task; remove a feature from routes, aliases, startup wiring, tests, and docs.
- Do not write docs that restate code. Docs record decisions (ADRs), vision, vocabulary and procedures the code cannot show. Record a new decision as a section in the matching `docs/adr/<area>.md`, headed with the next ADR number; edit the section in place when a later decision changes it.

## Schema

- Put each semantic change in a new `crates/common/migrations/<UTC YYYYMMDDHHMMSS>_description.sql`. Never edit a merged migration; follow [docs/schema.md](docs/schema.md).

## Testing

- Unit tests guard deterministic contracts: logic, functions, schemas, APIs. Write, update, and run them when a change touches one. A change limited to prompts or agent behavior writes and runs no unit tests; [evals](docs/agents/development.md) check that behavior.
- Write unit tests before the implementation they cover. Highly prefer E2E tests as the sole testing mechanism; use them for complex behavior and save a verifiable, repeatable artifact at the end of each E2E run. When isolation is necessary, enumerate failure modes before writing the test and implementation.
- Assert observable behavior and cover distinct failure modes; keep meaningful checks intact. A tampered random value (token, signature, cookie) must differ from the original: replace a character with one chosen to differ, never a fixed one.
- Put Rust unit tests in sibling `foo_tests.rs` files wired from `foo.rs` with `#[cfg(test)]` and `#[path = "foo_tests.rs"]`. Register integration modules in `crates/<crate>/tests/it/main.rs`; use `tests/support/` for shared fixtures. Real-model evals are the exception: they live in the ignored `crates/server/tests/eval` target.
- Test modules run in parallel in one process. Give each test its own temporary state and `RUSHDINO_HOME`, bind listeners to `127.0.0.1:0`, and pass child environment with `Command::env` rather than setting process-wide variables.

## Runtime and product

- In the web app, wrap long page content and independently scrolling panels in the shared shadcn `ScrollArea`. Constrain flex/grid height with `min-height: 0` and give each content region one vertical scroll owner; avoid nested native page scrollbars. Preserve chat's ScrollArea-backed MessageScroller anchoring. Verify wheel/keyboard scrolling, reachable bottom content, and no horizontal page overflow on desktop and mobile.
- Keep dialog/sheet close controls and action footers outside their scrolling body, and verify them on short mobile viewports. Present readable labels, summaries and form controls in ordinary user flows; reserve raw JSON, internal identifiers and diagnostic payloads for tracing or logs.

- Local development defaults to `~/.rushdino` to reuse the operator's config, providers and data; respect an explicit `RUSHDINO_HOME`. Use a disposable `RUSHDINO_HOME=<tmpdir>` for tests and isolated sanity runs. Store secrets in `credentials.toml`, never `config.toml`; keep secrets out of logs, traces, errors, and evidence artifacts.
- The web and macOS apps manage Telegram connections; the web and macOS apps answer agent questions in chat; a Telegram run asks and is answered in its chat. The CLI handles bootstrap, service control, and hard repair.
- If you are Claude Code, every UI change updates the [RushDino Mock](https://claude.ai/artifact/F5Nvbv3AnkCTgNvWC4iAB5) canvas on Claude Design in the same task, including affected screens, interactions, and states; shared parts live in the [Design System](https://claude.ai/artifact/Sy3N6Ah5z8psCYRYcECtdC).
- Follow [DESIGN.md](DESIGN.md) for colour, type, components and voice. A token change updates `macos/Sources/RushDinoMac/Theme.swift`, `web/src/styles/tokens.css`, `landing/app/globals.css` and the Design System artifact together.

## Verification

- Before calling work done and before every push, these must pass:

  ```sh
  cargo check --workspace
  cargo clippy --workspace --all-targets -- -D warnings
  ```

  plus the tests of what the change touches: the affected crates' unit tests and the integration test modules for the changed area (`cargo test -p <crate> --lib`, `cargo test -p <crate> --test it <module>`).
- Run the full `cargo test --workspace` only when the user asks, or before a release; CI runs it on pushes and pull requests to `main`.
- Run focused checks while iterating. Format touched Rust files with `cargo fmt -p <crate>` or `rustfmt <file>`.
- For macOS, use `./scripts/build-and-run.sh --macos [smoke|release]` and `cd macos && swift test`. For TypeScript workspaces, use Bun and the committed `bun.lock` with `bun install --frozen-lockfile`. For landing, use `landing/package.json`; capture screenshots with `bun scripts/landing-shots.mjs`.

## Git

- Branch from an up-to-date `dev`; PRs target `dev`; `main` is release-only.
- Use branch names `<type>/<topic>` and commit subjects `<type>(<scope>): <subject>`. Types are `feat`, `fix`, `refactor`, `perf`, `test`, `docs`, `ci`, and `chore`; CI commits use `ci: <subject>`.
- Keep `<topic>` short and kebab-case. Use the crate or area as `<scope>`, without the `rushdino-` prefix. Subjects are imperative, lowercase, under about 72 characters, and have no trailing period.
- Keep one logical change per commit; explain non-obvious reasons in the body. Breaking config, API, or schema changes use `feat(<scope>)!:` and a `BREAKING CHANGE:` footer.
