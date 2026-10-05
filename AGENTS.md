# AGENTS.md

RushDino is a local AI workspace: a persistent agent team with one outward identity carries out the user's work across projects on the user's own machine. The goal is delegated work the user can trust, backed by full tracing, quality control, and self-improvement from measured results. It ships as a native macOS app that launches a local Rust server on a free loopback port, a Telegram gateway for the local owner (a private chat, plus allowed groups), and a recovery CLI that can also run the server headless on port `28847`; domain terms are in `CONTEXT.md`, decisions in `docs/adr/`.

## Rules
- NEVER write unit tests after you write code.
- Highly prefer E2E tests as the sole testing mechanism. Use them to verify complex features work. At the end of E2E tests, produce a verifiable and repeatable artifact.
- If you must test a system in isolation, first write down all the ways it could fail, then write the code.
- Keep comments rare and short. Don't add comments that explain why the code was written this way, what it replaced, or workarounds (e.g. `// Custom disclosure: the system one floats at the far right on hover.`); the code and commit message carry that.
- Clean legacy or dead code you found while doing tasks.
- Every UI change must update `docs/design/mock.html` in the same task, including the affected screens, interactions and states, so the mock reflects the implemented UI.

## Layout

| Path | Role |
| ---- | ---- |
| `crates/common` | Config (`config/`: schema, provider, telegram, credentials, load), SQLite pool + migrations (`db.rs`, `migrations/`), shared models, Plan graph types, command contracts and envelope (`commands/`), the Jev client (`jev.rs`), model prices (`pricing.rs`), the starter team (`starter_team.rs`), bundled-skill sync (`asset_sync.rs`), shared helpers (`digest.rs`, `text.rs`, `time.rs`) |
| `crates/server` | Axum server binary `rushdino-server`: `routes/`, WebSocket chat, the input-request gate, boot wiring (`startup.rs`), the active provider (`provider_runtime.rs`), MCP server tools (`mcp_manager.rs`), project existence checks (`project_store.rs`), daily trace and Epoch sweeps (`trace_retention.rs`, `epoch_retention.rs`), the Telegram gateway (`telegram/`), `orchestration/` (Plan dispatch, Plan store), `coding_agents/` (local coding-agent CLIs: detection, headless Claude Code runs), `codex_app_server/` (the Seatbelt-confined `codex app-server` worker and JSON-RPC client) behind `codex_images/` and `codex_dictation/` (page in `dictation/`), Antigravity images (`antigravity_images/`), `commands/` (command admission for HTTP, CLI and the agent `command` tool) |
| `crates/agent` | Agent engine (`engine_*.rs`), the ReAct turn loop (`react_loop.rs`, `react_loop/`), tool-call execution and usage accounting (`tool_dispatch.rs`), tools (`tool_registry.rs`, `tools/`), assistant run queue (`runtime/`), agent team, Plan node execution, cron (`cron_manager.rs`, `cron_expr.rs`), compaction, spans and token analytics (`tracing/`), the spend ledger and daily caps (`spend/`), prompt snapshots (`epoch/`), Experiments and Trials (`experiments/`, `workspace_fork/`), learning reviews (`learning_*.rs`), the kill switch and auto-pause (`safety/`), the Project scope of a run (`project_scope.rs`), the dangerous-command question for shell calls (`danger.rs`, `tools/danger_gate.rs`), Seatbelt for shell commands and the coding agent (`seatbelt.rs`), each Project's Library index and search (`library/`) and its Specs and their revisions (`specs/`) |
| `crates/providers` | LLM providers: Anthropic, OpenAI-compatible chat completions (`openai/completions*.rs`: request body, SSE stream), Responses and Codex Responses (`openai/responses*.rs`, `openai/codex_responses.rs`); model catalog (`catalog.rs`), model tiers (`tier.rs`), subscription quota (`subscription_quota.rs`) |
| `crates/security` | Policy, audit, HMAC auth, taint, guardrails, dangerous shell command detection (`shell_danger.rs`), rate limits, validation, root-confined file operations (`workspace_fs.rs`), task grants and credentials (`grants.rs`), Seatbelt domain policy (`confinement.rs`); does not depend on `common` |
| `crates/supervisor` | Binary `rushdino-supervisor`: per-task native helper (`serve/`: launch, monitor, input, stop, recover) that journals (`journal.rs`), launches, observes, adopts after a restart and stops Seatbelt-confined `exec.process` domains (membership by label, `label.rs`) and `exec.script` QuickJS workers (`script.rs`), whose output a separate drainer (`child.rs`) writes to domain-private files; the server speaks its HMAC protocol (`protocol.rs`), domains reach their task only through the inherited task channel (`channel.rs`) |
| `crates/cli` | Binary `rushdino`: `commands/` (init, configure, start, stop, upgrade, downgrade, reset, uninstall, status, health, doctor, kill switch, sessions, agents, cron, Plan repair, and the catalog's `rushdino <scope> <action>` commands in `scoped.rs`), launchd/systemd services (`service/`) |
| `crates/auth` | OAuth sign-in and token lifecycle (`sign_in.rs`: start, complete, a valid access token), PKCE flows per provider (`oauth_pkce/`) |
| `crates/knowledge-graph` | Local SQLite knowledge graph |
| `crates/workspace-hack` | Generated by `cargo hakari` from `.config/hakari.toml`; change it only through `cargo hakari` (see Build and verify) |
| `macos/` | Desktop client Swift package: library `RushDinoCore` (API client, models; unit-tested) and executable `RushDinoMac` (SwiftUI app, bundled as `RushDino.app`: `AppStore+*.swift` state, `Views/`, `SmokeTest+*.swift`); bundles and launches `rushdino-server` |
| `landing/` (Next.js) | Separate npm project; commands in its `package.json` |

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
- `target/` keeps every artifact set it has built. `crates/workspace-hack` gives every command (`--workspace`, any `-p` subset, tests, the Xcode build) one feature set, so they all share one set of about 3.5 GB:
  - After adding or changing a dependency, or adding a workspace member, run `cargo hakari generate && cargo hakari manage-deps` (install: `cargo install --locked cargo-hakari`) and commit the result.
  - Build with the configured profile and features; a per-command `--features`, `RUSTFLAGS` or `CARGO_INCREMENTAL` adds another full set.
  - A `Cargo.lock` change leaves the old set behind. `scripts/prune-target.sh` removes it, and after `scripts/prune-target.sh install` (once per clone; the hooks serve every worktree) it runs on each merge, checkout or rebase that changes `Cargo.lock`. Run `cargo clean` after a Rust upgrade.
- Run `cargo fmt` on the files you touched (`cargo fmt -p <crate>` or `rustfmt <file>`), keeping unrelated uncommitted edits intact.
- Dead code: `python3 scripts/deadcode.py --build` lists unused dependencies, `pub` items nothing references, uncompiled `.rs` files and unmentioned scripts (needs `cargo install --locked cargo-machete`). Add `--full` before a cleanup for per-symbol Rust references from a rust-analyzer index (`RUST_ANALYZER="rustup run 1.98.0 rust-analyzer"`; older versions miss method calls) and Swift dead code via periphery 3.8.0; it takes a few minutes. Delete what it finds and let the compiler confirm; record a finding you keep, with the reason, in `.config/deadcode.toml`.
- macOS dev loop: `./scripts/dev-watch.sh` rebuilds and reloads the app when `macos/Sources` changes. Landing screenshots: `node scripts/landing-shots.mjs`.
- Performance: `python3 scripts/benchmark.py` builds the release server, measures it on a disposable home against a mock LLM and writes `dist/benchmarks/<run>/`; run it before and after a change that can affect boot time, memory or per-turn latency, passing `--compare <earlier results.json>`.
- macOS app: `./scripts/build-and-run.sh [smoke|release]`, unit tests `cd macos && swift test`. All shell scripts live in `scripts/` (`release.sh`, `install.sh`, `sign-and-notarize.sh`, `xcode-bundle-server.sh`, `prune-target.sh`).

## Local runtime

- Runtime home is `~/.rushdino` (`config.toml`, `credentials.toml`, SQLite DB). Set `RUSHDINO_HOME=<tmpdir>` for manual runs and tests so the operator's real instance stays untouched.
- Secrets belong in `credentials.toml`, never in `config.toml`.

## Code conventions

- Errors: return `rushdino_common::Result` / `AppError`; log background-task failures with `tracing` and keep the server running.
- SQL: runtime `sqlx::query(...)` with bound parameters (the codebase uses no `query!` macros). The baseline groups related tables by feature, starting at `crates/common/migrations/20261005151800_projects.sql`; each feature file includes its tables, indexes, triggers, views and seed rows. The table map is in `docs/schema.md`. `db::open_and_migrate` backs up and rebuilds databases older than this baseline and refuses unknown versions at or after it. Schema changes go in a new `<UTC YYYYMMDDHHMMSS>_description.sql` (the `sqlx migrate add` format); one semantic change per migration, never edit a migration once it is merged.
- Tests: unit tests in a sibling `foo_tests.rs` wired from `foo.rs` via `#[cfg(test)] #[path = "foo_tests.rs"] mod tests;`; integration tests are modules of `crates/<crate>/tests/it/main.rs`, so each crate links one test binary (run one with `--test it <module>::`), with shared helpers under `tests/support/`. A crate's modules run in parallel in one process, so each test keeps its state local: its own temp dir and `RUSHDINO_HOME`, listeners bound to `127.0.0.1:0`, and environment passed to child processes with `Command::env` rather than set on the test process.
- Keep files small and split by concern (existing pattern: `engine_chat.rs`, `engine_cron.rs`, `plan_service.rs`, ...). Grep for an existing module or tool before adding a parallel one.
- Removing a feature means removing it fully: routes, aliases, startup migrations, tests, docs references.

## Product constraints

- UI-first: the desktop app is the operator surface and manages Telegram connections and answers the agent's questions; the CLI is for bootstrap, service control, and hard repair.
- Workspace invariants (required files, schema) are enforced in code at request boundaries, not delegated to LLM instructions.
- AGENTS.md describes only what exists now. Delete legacy and dead code instead of documenting it; no "X was removed" or "do not reintroduce" notes.

## Docs

- The code is the reference; `ARCHITECTURE.md` holds the high-level model.
- Known gaps we shipped with are in `docs/tech-debt.md`; delete an entry when you fix it.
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
