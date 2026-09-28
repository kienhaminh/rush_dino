# AGENTS.md

RushDino is a local AI workspace: a persistent agent team with one outward identity carries out the user's work across projects on the user's own machine. The goal is delegated work the user can trust, backed by approval gates, full tracing, quality control, and self-improvement from measured results. It ships as a native macOS app that launches a local Rust server (port `28847`), a Telegram private chat gateway for the local owner, and a recovery CLI; domain terms are in `CONTEXT.md`, decisions in `docs/adr/`.

## Rules
- NEVER write unit tests after you write code.
- Highly prefer E2E tests as the sole testing mechanism. Use them to verify complex features work. At the end of E2E tests, produce a verifiable and repeatable artifact.
- If you must test a system in isolation, first write down all the ways it could fail, then write the code.
- Keep comments rare and short. Don't add comments that explain why the code was written this way, what it replaced, or workarounds (e.g. `// Custom disclosure: the system one floats at the far right on hover.`); the code and commit message carry that.
- Clean legacy or dead code you found while doing tasks.

## Layout

| Path                                    | Role                                                                                                                                                                                                                                               |
| --------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `crates/common`                         | Config (`config.rs`), SQLite pool + migrations (`db.rs`, `migrations/`), shared models, Plan graph types, command contracts and envelope (`commands/`)                                                                                             |
| `crates/server`                         | Axum server binary `rushdino-server`: `routes/`, WebSocket chat, approval/guardrail gates, `orchestration/` (Plan dispatch, Plan store), `coding_agents/` (local coding-agent CLIs: detection, headless Claude Code runs behind the approval gate), `commands/` (command admission for HTTP, CLI and the agent `command` tool) |
| `crates/agent`                          | Agent engine (`engine_*.rs`), agent team, Plan node execution, cron, compaction, the Project scope of a run (`project_scope.rs`), each Project's Library index and search (`library/`) and its Specs and their revisions (`specs/`)               |
| `crates/providers`                      | LLM providers (OpenAI-compatible, Anthropic) + model catalog                                                                                                                                                                                       |
| `crates/security`                       | Policy, audit, HMAC auth, taint, guardrails, rate limits, validation, Seatbelt domain policy (`confinement.rs`)                                                                                                                                                                               |
| `crates/supervisor`                     | Binary `rushdino-supervisor`: per-task native helper that journals, launches, observes, adopts after a restart and stops Seatbelt-confined `exec.process` domains and `exec.script` QuickJS workers (`script.rs`), whose output a separate drainer writes to domain-private files; the server speaks its HMAC protocol (`protocol.rs`), domains reach their task only through the inherited task channel (`channel.rs`) |
| `crates/cli`                            | Binary `rushdino` (init/start/stop/upgrade, Plan repair commands)                                                                                                                                                                                  |
| `crates/auth`, `crates/knowledge-graph` | OAuth PKCE, local SQLite knowledge graph                                                                                                                                                                                                           |
| `macos/`                                | Desktop client: SwiftUI Swift package, binary `RushDino`; bundles and launches `rushdino-server`                                                                                                                                                   |
| `landing/` (Next.js)                    | Separate npm project; commands in its `package.json`                                                                                                                                                                                               |

## Build and verify

- `.cargo/config.toml` (untracked, gitignored) uses `sccache` as `rustc-wrapper`; builds fail without sccache installed. Each checkout and `.worktrees/*` builds into its own `target/`; do not share a target dir between branches, since parallel builds overwrite workspace-crate artifacts.
- Parallel work goes in a worktree under `.worktrees/`, created from the main checkout:
  ```bash
  git worktree add .worktrees/<topic> -b <type>/<topic> dev
  mkdir -p .worktrees/<topic>/.cargo && cp .cargo/config.toml .worktrees/<topic>/.cargo/
  cp -c -R target .worktrees/<topic>/target   # APFS clone: third-party crates are not rebuilt
  ```
  A worktree adds about 1.2 GB once built. Keep at most five at a time and run `git worktree remove .worktrees/<topic>` after the branch merges.
- CI gate, all three must be green before calling work done:
  ```bash
  cargo check --workspace
  cargo clippy --workspace -- -D warnings
  cargo test --workspace
  ```
  Iterate with `-p <crate>` (e.g. `cargo test -p rushdino-server --test it system_smoke::`), then run the full gate.
- Run `cargo fmt` on the files you touched (`cargo fmt -p <crate>` or `rustfmt <file>`), keeping unrelated uncommitted edits intact.
- macOS app: `./scripts/build-and-run.sh [smoke|release]`, unit tests `cd macos && swift test`. All shell scripts live in `scripts/` (`release.sh`, `install.sh`, `sign-and-notarize.sh`, `xcode-bundle-server.sh`).

## Local runtime

- Runtime home is `~/.rushdino` (`config.toml`, `credentials.toml`, SQLite DB). Set `RUSHDINO_HOME=<tmpdir>` for manual runs and tests so the operator's real instance stays untouched.
- Secrets belong in `credentials.toml`, never in `config.toml`.

## Code conventions

- Errors: return `rushdino_common::Result` / `AppError`; log background-task failures with `tracing` and keep the server running.
- SQL: runtime `sqlx::query(...)` with bound parameters (the codebase uses no `query!` macros). The schema starts at `crates/common/migrations/20260925172557_baseline.sql`; `db::open_and_migrate` backs up and rebuilds databases older than it. Schema changes go in a new `<UTC YYYYMMDDHHMMSS>_description.sql` (the `sqlx migrate add` format); one semantic change per migration, never edit a migration once it is merged.
- Tests: unit tests in a sibling `foo_tests.rs` wired from `foo.rs` via `#[cfg(test)] #[path = "foo_tests.rs"] mod tests;`; integration tests are modules of `crates/<crate>/tests/it/main.rs`, so each crate links one test binary (run one with `--test it <module>::`), with shared helpers under `tests/support/`. A crate's modules run in parallel in one process, so each test keeps its state local: its own temp dir and `RUSHDINO_HOME`, listeners bound to `127.0.0.1:0`, and environment passed to child processes with `Command::env` rather than set on the test process.
- Keep files small and split by concern (existing pattern: `engine_chat.rs`, `engine_cron.rs`, `plan_service.rs`, ...). Grep for an existing module or tool before adding a parallel one.
- Removing a feature means removing it fully: routes, aliases, startup migrations, tests, docs references.

## Product constraints

- UI-first: the desktop app is the operator surface and manages Telegram connections and approvals; the CLI is for bootstrap, service control, and hard repair.
- Workspace invariants (required files, schema) are enforced in code at request boundaries, not delegated to LLM instructions.
- AGENTS.md describes only what exists now. Delete legacy and dead code instead of documenting it; no "X was removed" or "do not reintroduce" notes.

## Docs

- The code is the reference; `ARCHITECTURE.md` holds the high-level model.
- Workspace templates live in `crates/common/templates/`, model prices in `crates/common/data/provider-model-prices.json`.
- Brand and design system: `docs/brand/BRAND.md`; colour and type values live in `docs/brand/tokens.json`, mirrored by `macos/Sources/RushDinoMac/Theme.swift` and `landing/app/globals.css`. Run `python3 scripts/brand-preview.py` after changing tokens.
- Bundled skills live in `crates/common/src/skills/<name>/` (`SKILL.md` plus `evals/suite.json`); embedded ones are listed in `crates/common/src/skills.rs`.

## Git

Branch from an up-to-date `dev`; PRs target `dev` (`main` is release-only). Pick the type by the change's intent; the branch prefix and commit type match:

| Change                          | Branch             | Commit                   |
| ------------------------------- | ------------------ | ------------------------ |
| New capability                  | `feat/<topic>`     | `feat(<scope>): ...`     |
| Bug fix                         | `fix/<topic>`      | `fix(<scope>): ...`      |
| Restructure, no behavior change | `refactor/<topic>` | `refactor(<scope>): ...` |
| Performance                     | `perf/<topic>`     | `perf(<scope>): ...`     |
| Tests only                      | `test/<topic>`     | `test(<scope>): ...`     |
| Docs only                       | `docs/<topic>`     | `docs(<scope>): ...`     |
| CI workflows                    | `ci/<topic>`       | `ci: ...`                |
| Deps, tooling, cleanup          | `chore/<topic>`    | `chore(<scope>): ...`    |

- `<topic>`: short kebab-case, e.g. `feat/plan-retries`, `fix/macos-sidebar-collapse`.
- `<scope>`: the crate or area touched, without the `rushdino-` prefix: `orchestration`, `server`, `agent`, `macos`, `providers`, `cli`, ...
- Subject: imperative, lowercase, no trailing period, under ~72 chars. Body explains *why* when not obvious.
- Before every push, run the CI gate from "Build and verify".
- One logical change per commit; a branch that mixes a fix into a feature gets two commits, each with its own type.
- Breaking change to config, API, or DB schema: `feat(<scope>)!: ...` plus a `BREAKING CHANGE:` footer.
