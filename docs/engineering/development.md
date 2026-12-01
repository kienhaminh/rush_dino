---
title: "Development"
---

## Worktrees and build isolation

- Keep at most two linked worktrees (every entry in `git worktree list` besides the main checkout, including `.claude/worktrees/`), each with its own `target/`.
- Manage worktrees via `scripts/worktree/`: `create.sh <type>/<topic> --base origin/dev`, `setup.sh <path>`, `start.sh <config> --worktree <path>`, `status.sh`, `remove.sh <type>/<topic> --confirm-disposable`, and `gc.sh --into dev`.
- `--confirm-disposable` asserts ownership, stopped processes, and safe deletion (ask owner otherwise); `--force` handles dirty trees; `--delete-branch` requires a merge into `--into`.

## Dependencies and build output

- Update `crates/workspace-hack` only via `cargo hakari generate && cargo hakari manage-deps` (`cargo install --locked cargo-hakari` requires approval).
- Build with `scripts/dev-build.sh`; where `sccache` fails (e.g., worktree/sandbox), prefix manual `cargo` commands with `RUSTC_WRAPPER=""`.
- `scripts/dev-build.sh` and `scripts/measure-tests.py` auto-prune stale orphan artifacts (`scripts/prune-target.sh stale [--dry-run]`). Wrap manual test runs with `scripts/prune-target.sh run cargo test ...`; run `scripts/prune-target.sh` only when `target/` ≥ 10G or `Cargo.lock` changed; reserve `cargo clean` for toolchain upgrades; never run `scripts/prune-target.sh install` without approval.

## Dead-code analysis

- Run `python3 scripts/deadcode.py --build` (`--full`); requires `cargo-machete` and `RUST_ANALYZER="rustup run 1.98.0 rust-analyzer"`. Record kept exceptions in `.config/deadcode.toml`.

## Dev entrypoints and tools

- **Desktop + Server (live dev)**: `./scripts/dev-server-desktop.sh` (alias `./scripts/dev-watch.sh`, which defaults to the desktop; `--desktop` is still accepted; supports `--reset`, `--desktop-only`, `--once`, `RUSHDINO_DEV_SERVER_LOGS=1`) for standalone `crates/desktop/` (`rust-toolchain.toml` = `1.100.1`), running independent Server (`target/`) and Desktop (`crates/desktop/target/`) `cargo-watch` loops with persistent dev UI state; run `clippy` + `test` only before committing. Run `rushdino stop` first if another backend owns `~/.rushdino` (or set `RUSHDINO_HOME`).
- **App bundle**: `./scripts/build-and-run.sh [run|build|release]` builds the server and desktop and assembles `dist/RushDino.app` (bundle files in `crates/desktop/bundle/`); `scripts/sign-and-notarize.sh` signs, notarizes and staples it and requires explicit authorization.
- **Landing (`landing/`)**: use Bun (`bun install --frozen-lockfile`, `bun run <script>`).
- **Diagnostics**: `python3 scripts/benchmark.py [--compare <prev.json>]` for boot/memory/latency; `RUST_LOG=info,rushdino_latency=debug` for slow turns (`rushdino_latency` in `crates/server`); `python3 -m unittest discover -s scripts/tests`; `RUSHDINO_HOME=<home> scripts/sanity/inspect.sh messages|runs|spans` for read-only DB inspection.
- **Real-model evals & live checks** (run separately from `cargo test --workspace`; see `crates/server/tests/eval/main.rs` for env options):
  - Main agent: `RUSHDINO_EVAL_HOME=<home> RUSHDINO_EVAL_PROFILE=<profile> cargo test -p rushdino-server --test eval -- --ignored --nocapture`
  - Reviewer security: `RUSHDINO_EVAL_HOME=<copy> cargo test -p rushdino-server --test eval reviewer_security -- --ignored --nocapture`
  - Live Claude tool replay: `cargo test -p rushdino-server --test it live_claude_subscription_replays_tool_history -- --ignored --nocapture`

## Test timing

- Measure suites with `python3 scripts/measure-tests.py <label> --out-dir .measure-out [--compile-first] [-- <cargo args>]` (defaults to `cargo test --workspace --no-fail-fast`).
- Keep `RUST_TEST_THREADS` machine-local in gitignored `.cargo/config.toml` (never hardcode in shared config; drop to `8` under memory pressure).
