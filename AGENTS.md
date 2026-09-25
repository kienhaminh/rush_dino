# AGENTS.md

RushDino is a local AI assistant platform: a Rust workspace with an Axum API server (port `28847`, no browser UI), a native macOS client (SwiftUI, `macos/`), a recovery CLI, and channel adapters (Telegram, Discord, Slack). Current focus is **dynamic workflows** (the `work` tool, immutable DAG revisions, source-scoped conversations) alongside the process orchestration pilot.

## Layout

| Path                                            | Role                                                                                                                                           |
| ----------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| `crates/common`                                 | Config (`config.rs`), SQLite pool + migrations (`db.rs`, `migrations/`), shared models, orchestration types/validation                         |
| `crates/server`                                 | Axum server binary `rushdino-server`: `routes/`, WebSocket chat, approval/guardrail gates, `orchestration/` (activation, work admission/store) |
| `crates/agent`                                  | Agent engine (`engine_*.rs`), agent team, workflow node execution, cron, compaction                                                                             |
| `crates/providers`                              | LLM providers (OpenAI-compatible, Anthropic) + model catalog                                                                                   |
| `crates/gateway`                                | Channel-agnostic ingress/router/session/delivery                                                                                               |
| `crates/extensions/{telegram,discord,slack}`    | Channel adapters                                                                                                                               |
| `crates/security`                               | Policy, audit, HMAC auth, taint, sandbox, egress                                                                                               |
| `crates/acp`                                    | Agent Client Protocol bridge for external coding agents                                                                                        |
| `crates/cli`                                    | Binary `rushdino` (init/start/stop/upgrade, orchestration commands)                                                                            |
| `crates/auth`, `knowledge-graph`, `skill-graph` | OAuth PKCE, knowledge graph (neo4rs), skill scoring                                                                                            |
| `macos/`                                        | Desktop client: SwiftUI Swift package, binary `RushDino`; bundles and launches `rushdino-server`                                               |
| `landing/` (Next.js), `mobile/` (Expo)          | Separate npm projects; commands in each `package.json`                                                                                         |

## Build and verify

- `.cargo/config.toml` (untracked, gitignored) uses `sccache` as `rustc-wrapper`; builds fail without sccache installed. Each checkout and `.worktrees/*` builds into its own `target/`; do not share a target dir between branches, since parallel builds overwrite workspace-crate artifacts.
- CI gate, all three must be green before calling work done:
  ```bash
  cargo check --workspace
  cargo clippy --workspace -- -D warnings
  cargo test --workspace
  ```
  Iterate with `-p <crate>` (e.g. `cargo test -p rushdino-server --test it pilot_work::`), then run the full gate.
- Run `cargo fmt` on the files you touched (`cargo fmt -p <crate>` or `rustfmt <file>`), keeping unrelated uncommitted edits intact.
- macOS app: `./scripts/build-and-run.sh [smoke|release]`, unit tests `cd macos && swift test`. All shell scripts live in `scripts/` (`release.sh`, `install.sh`, `sign-and-notarize.sh`, `xcode-bundle-server.sh`).

## Local runtime

- Runtime home is `~/.rushdino` (`config.toml`, `credentials.toml`, SQLite DB). Set `RUSHDINO_HOME=<tmpdir>` for manual runs and tests so the operator's real instance stays untouched.
- Secrets belong in `credentials.toml`, never in `config.toml` or orchestration profiles.

## Code conventions

- Errors: return `rushdino_common::Result` / `AppError`; log adapter failures with `tracing` and keep the gateway running.
- SQL: runtime `sqlx::query(...)` with bound parameters (the codebase uses no `query!` macros). Schema changes go in a new `crates/common/migrations/NNN_description.sql`, next number after the highest existing file; one semantic change per migration, never edit a shipped migration.
- Tests: unit tests in a sibling `foo_tests.rs` wired from `foo.rs` via `#[cfg(test)] #[path = "foo_tests.rs"] mod tests;`; integration tests in `crates/<crate>/tests/` with shared helpers under `tests/support/`.
- Keep files small and split by concern (existing pattern: `engine_chat.rs`, `engine_cron.rs`, `work_admission.rs`, ...). Grep for an existing module or tool before adding a parallel one.
- Removing a feature means removing it fully: routes, aliases, startup migrations, tests, docs references.

## Product constraints

- UI-first: the desktop app is the operator surface; the CLI is for bootstrap, service control, and hard repair.
- Workspace invariants (required files, schema) are enforced in code at request boundaries, not delegated to LLM instructions.
- Past corrections and the rules derived from them: `tasks/lessons.md` — read before product-surface or cleanup work, and append a lesson after a user correction.
- AGENTS.md describes only what exists now. Delete legacy and dead code instead of documenting it; no "X was removed" or "do not reintroduce" notes.

## Docs

- The code is the reference; `ARCHITECTURE.md` holds the high-level model.
- Workspace templates live in `crates/common/templates/`, model prices in `crates/server/data/provider-model-prices.json`.

## Git

Branch from an up-to-date `dev`; PRs target `dev` (`main` is release-only). Pick the type by the change's intent; the branch prefix and commit type match:

| Change | Branch | Commit |
|--------|--------|--------|
| New capability | `feat/<topic>` | `feat(<scope>): ...` |
| Bug fix | `fix/<topic>` | `fix(<scope>): ...` |
| Restructure, no behavior change | `refactor/<topic>` | `refactor(<scope>): ...` |
| Performance | `perf/<topic>` | `perf(<scope>): ...` |
| Tests only | `test/<topic>` | `test(<scope>): ...` |
| Docs only | `docs/<topic>` | `docs(<scope>): ...` |
| CI workflows | `ci/<topic>` | `ci: ...` |
| Deps, tooling, cleanup | `chore/<topic>` | `chore(<scope>): ...` |

- `<topic>`: short kebab-case, e.g. `feat/pilot-work-receipts`, `fix/telegram-startup-panic`.
- `<scope>`: the crate or area touched, without the `rushdino-` prefix: `orchestration`, `server`, `agent`, `macos`, `providers`, `gateway`, `cli`, `telegram`, `mobile`, ...
- Subject: imperative, lowercase, no trailing period, under ~72 chars. Body explains *why* when not obvious.
- One logical change per commit; a branch that mixes a fix into a feature gets two commits, each with its own type.
- Breaking change to config, API, or DB schema: `feat(<scope>)!: ...` plus a `BREAKING CHANGE:` footer.
