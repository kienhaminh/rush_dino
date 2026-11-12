# Development procedures

## Worktrees and build isolation

- Keep at most two linked worktrees, counting every entry of `git worktree list` besides the main checkout, Claude Code's `.claude/worktrees/` included. At the limit, reuse a worktree assigned to this task or ask which can be released. Give every checkout its own `target/`; parallel builds cannot share one because they overwrite workspace-crate artifacts. The local, gitignored `.cargo/config.toml` uses `sccache` as `rustc-wrapper`; use the fallback below if it is unavailable.
- Manage worktrees with `scripts/worktree/`. They live in `.rushdino/worktrees/<name>`, beside the server's environments, and every script also works from inside a worktree:

  ```sh
  scripts/worktree/create.sh <type>/<topic> --base origin/dev  # create or reopen; prints the path
  scripts/worktree/setup.sh <path>                             # rerun the setup hook
  scripts/worktree/start.sh <configuration> --worktree <path>  # run a .claude/launch.json server
  scripts/worktree/status.sh                                   # name, branch, clean, merged, owner
  scripts/worktree/remove.sh <type>/<topic> --confirm-disposable  # only after confirming ownership and stopped processes
  scripts/worktree/gc.sh --into dev                            # preview clean, merged candidates; never deletes
  ```

- `create.sh` copies the gitignored files listed in `.worktreeinclude` (the cargo config and `.env` files), then runs `.rushdino/hooks/worktree-setup`. The hook clones `target/` through APFS copy-on-write, keeping each checkout's output separate, and installs `web/` dependencies. The server prepares every environment worktree the same way before `[setup] run`, with the hook under the setup fence and timeout. Claude Code reads the same `.worktreeinclude` and `.claude/launch.json`.
- Each `.claude/launch.json` configuration reads its port as `${PORT:-<default>}`; `start.sh` picks a free `PORT` when the default is busy and refuses a configuration that writes the port literally in `runtimeArgs` or `env`.
- `--confirm-disposable` asserts that the worktree belongs to this task, its processes have stopped and all contents, including ignored files, can be discarded; scripts cannot infer those facts. Otherwise ask its owner. Tracked or untracked changes additionally require `--force`; locked worktrees stay protected. Branches stay unless `--delete-branch` is requested and merged into `--into`. Environments use `rushdino env rm`.

## Dependencies and build output

- `crates/workspace-hack` is generated from `.config/hakari.toml`; change it only through `cargo hakari`. After adding or changing a dependency, or adding a workspace member, run `cargo hakari generate && cargo hakari manage-deps` and include the generated changes. Installing tools into shared Cargo/toolchain directories requires approval; for Hakari, the installation command is `cargo install --locked cargo-hakari`.
- Build with `scripts/dev-build.sh`. Where `sccache` is missing or fails (for example in a worktree or sandbox), it rebuilds with `RUSTC_WRAPPER=""`; there, prefix manual `cargo` commands with `RUSTC_WRAPPER=""` too. On macOS it then ad-hoc re-signs `target/debug/rushdino-supervisor`, which must happen after every build or the supervisor will not run.
- Build with the configured profile and features. Per-command `--features`, `RUSTFLAGS`, or `CARGO_INCREMENTAL` creates another artifact set.
- Cargo never removes all obsolete target artifacts. Successful `dev-build.sh` builds and `measure-tests.py` runs automatically invoke conservative orphan cleanup without another build. Preview with `scripts/prune-target.sh stale --dry-run`; apply with `scripts/prune-target.sh stale`. A candidate must be older than `PRUNE_STALE_DAYS` (default 3, `0` disables cleanup), have dep-info proving current workspace-source ownership, and have no Cargo fingerprint. Every fingerprint-backed build/test/check/clippy/feature variant stays, regardless of age. Third-party artifacts, executables, hardlinks, symlinks, unknown files and units containing recent content stay. Reports show logical bytes, not guaranteed reclaimed APFS blocks.
- Managed build/measurement coordinators hold an exclusive execution lease through compilation, tests and cleanup; cleanup also holds Cargo's build lock. The coordinator keeps the lease descriptor out of its children, so a detached sccache or Supervisor cannot keep it locked after the command finishes. Only the coordinator's immediate managed entry point may skip acquiring another lease; descendants cannot reuse its marker. Wrap other test commands with `scripts/prune-target.sh run cargo test ...` to join that protection. Direct Cargo/test-binary execution does not acquire the lease: do not overlap it with explicit full pruning. A failed command keeps its artifacts; cleanup cannot turn a passing measurement into a failure or hide a test failure. Test evidence, runtime homes and shared Cargo/sccache caches are outside automatic cleanup.
- Orphan cleanup covers only this checkout's `target/debug/deps`; it is not a size quota and intentionally leaves fingerprint-backed variants, release output and incremental/build caches. Review disk usage separately if the retained working set is too large. A `Cargo.lock` change may justify the stronger, explicit `scripts/prune-target.sh` command, which invalidates workspace packages' dev/release artifacts and causes recompilation; it is not routine post-test cleanup. `scripts/prune-target.sh install` persistently changes Git hooks shared by every worktree and requires explicit approval. Reserve `cargo clean` for toolchain-upgrade maintenance, not routine build failures.

## Dead-code analysis

- `python3 scripts/deadcode.py --build` finds unused dependencies, unreferenced public items, uncompiled Rust files (a `mod` declared behind a cfg, such as another OS or a feature, counts as compiled), and unmentioned scripts. It requires `cargo-machete`, installable with `cargo install --locked cargo-machete`.
- Before removing findings, verify their references in the affected code and let the compiler confirm Rust removals. `--full` adds per-symbol Rust references; `--swift` separately opts into a Swift build/scan with periphery 3.8.0 when macOS checks are in scope. Set `RUST_ANALYZER="rustup run 1.98.0 rust-analyzer"`; older versions miss method calls. Record kept findings with reasons in `.config/deadcode.toml`.

## Focused development tools

- Use Bun for the `web/` and `landing/` TypeScript projects: install with `bun install --frozen-lockfile` inside the project, and run package scripts with `bun run <script>`. Run a standalone TypeScript source with `bun run path/to/file.ts`.
- `web/` type checks with TypeScript 7's native `tsc` (`@typescript/native`, `bun run typecheck` runs `tsc -b`). TypeScript 7 ships no JS API, so the `typescript` package is aliased to `@typescript/typescript6` for typescript-eslint; its compiler is `tsc6`. [`tsrs`](https://github.com/oxc-project/tsrs), the experimental Rust port, is installed for comparison: `bunx tsrs -b`.
- For changes affecting boot time, memory, or turn latency, run `python3 scripts/benchmark.py` before and after, then compare with `--compare <earlier results.json>`. It uses a disposable home and mock LLM.
- Default local development uses `./scripts/build-and-run.sh` (also `./scripts/dev-watch.sh`) to build/start the Rust backend and run `bun run dev` in `web/`. Open the one-time launch link it prints (through the gateway to Vite at `http://127.0.0.1:5173`; ADR 0063). Only Rust build inputs under `crates/`, `scripts/headless-js-worker`, and Cargo/toolchain configuration trigger a backend rebuild/restart; a failed rebuild keeps the old backend alive, and Bun/Vite stays running. `build` explicitly builds the production web bundle and Rust workspace without starting services. The session defaults to `~/.rushdino`, reusing the operator's config, provider credentials and database across restarts; set `RUSHDINO_HOME` explicitly to select another home. Stop an existing RushDino service with `rushdino stop` before starting dev so only one backend owns that home. Use `RUSHDINO_PORT` / `RUSHDINO_WEB_PORT` / `RUSHDINO_WEB_VITE_PORT` for the backend / gateway / Vite ports. The managed gateway defaults to stable loopback port `5183`; browser sessions live in the frontend origin's localStorage, so keep the Vite port stable too. The backend's built-in web listener is disabled for development. Ctrl+C stops both services and an active build. See `web/README.md` to use Vite with an existing backend.
- Web `dev`/`build` and native builds check the tracked `crates/agent/prompts/openui-prompt.txt` against the panel registry before bundling. If stale, preserve existing edits, then explicitly regenerate from `web/` with `bun run build:panel --write-prompt` and review the diff; ordinary builds never rewrite it.
- For macOS live development, `./scripts/dev-watch.sh --macos` rebuilds and reloads when `macos/Sources` changes; native modes use `./scripts/build-and-run.sh --macos [mode]`. Launch modes stop only the exact output app and its bundled server; build/release/smoke refuse to replace that app while running. `release` stays local; `scripts/sign-and-notarize.sh` is the separate, explicitly authorized Apple upload. Both scripts respect `RUSHDINO_DIST_DIR`.
- `python3 -m unittest discover -s scripts/tests` tests the web launcher, `dev-build.sh` and `inspect.sh` against stub tools and a disposable database.
- To inspect a manual or sanity run's database read-only, use `RUSHDINO_HOME=<disposable home> scripts/sanity/inspect.sh messages|runs|works|folders|spans`.
- Integration tests that run script Workflows, Task processes or environment services need the Supervisor. On macOS they use the signed `rushdino-supervisor` (build it first with `cargo build -p rushdino-supervisor`); on Linux `cargo test -p rushdino-server --test it` builds and uses `rushdino-supervisor-test`, the unconfined test backend (ADR 0062), so `support::supervisor_helper()` is the one place tests find the helper. Tests that need another macOS facility are ignored or compiled out elsewhere with the reason; [tech debt](../tech-debt.md) lists them.
- E2E child servers use the separate `rushdino-server-it` executable and explicitly apply the `test-support` AppState builder for higher, finite endpoint limits (ADR 0094). Cargo enables this feature through the server self dev-dependency. The production executable always keeps its fixed quotas, even in integration builds: WebSocket burst five, refilling at one per second. In-process test apps keep those defaults unless explicitly built with relaxed test state.
- Agent/server module fixtures and shared CLI server fixtures use `common::test_db` through a `test-support` dev-dependency to copy a migrated empty schema instead of rebuilding it per test. Each fixture owns its writable state and still validates migration history, including CLI restarts on an existing home. Use `memory_pool` only for single-connection memory fixtures, and `file_pool` for production-configured file pools; keep custom connection settings explicit. Migration/upgrade tests call the production database functions directly (ADR 0094).
- Main-agent behaviour (what Dino does, says, or asks) is checked by evals against a real model, not by asserting prompt wording in unit tests. Run `RUSHDINO_EVAL_HOME=<home with config.toml and credentials.toml> RUSHDINO_EVAL_PROFILE=<API-key profile> cargo test -p rushdino-server --test eval -- --ignored --nocapture`, never alongside `cargo test --workspace`, and read the scorecard (pass rate, time, tokens, cost per category) in `target/tmp/main_agent_eval.md` and the transcripts in `main_agent_eval.json`. `RUSHDINO_EVAL_CATEGORY` or `RUSHDINO_EVAL_ONLY` narrows the run, `RUSHDINO_EVAL_TRIALS` repeats it, and `RUSHDINO_EVAL_SHARDS` sets how many servers run side by side; the other settings are in the header of `crates/server/tests/eval/main.rs`. When you change the prompt or a behaviour it steers, add a scenario under `crates/server/tests/eval/scenarios/` scored on an outcome (files, database rows, events).
- The separate reviewer eval uses a copied home with a TypeSafe key and connected chat profile: `RUSHDINO_EVAL_HOME=<copy> cargo test -p rushdino-server --test eval reviewer_security -- --ignored --nocapture`. It checks real Jev judgments and an authorized cleanup in a disposable server home; results go to `target/tmp/reviewer_security.json`. Only the disposable cleanup command executes; Main uses its chat provider while review uses Jev.

## Retired environment databases

`postgres-template` environment declarations and `url_env` are retired. Use `none`
or `sqlite-copy` in new base commits. Historical environment rows stay readable;
if one still names an external database, removal/handoff refuses rather than
forgetting it. Stop its services, manually clean up the named external database,
then stop RushDino and back up its SQLite database before clearing only that row's
`workflow_environments.data_ref`. Restart and retry `rushdino env rm`. Never clear
the reference before confirming external cleanup; no migration drops databases.

## Test timing evidence

The `CI` workflow checks pushes and pull requests to `dev` and `main`; Release verification runs on version tags, not again on ordinary `dev` pushes. CI and Windows cancel superseded runs on the same branch or PR, but releases are not cancelled. Clippy checks every Rust target, so CI does not run a separate `cargo check` first. `swift test` builds both native targets through their test dependencies. Local verification follows the change-specific requirements in `CODING_STANDARDS.md`; Rust changes require both check and Clippy. Workflow configuration does not enable a workflow that has been disabled in GitHub.

```sh
python3 scripts/measure-tests.py baseline --out-dir .measure-out
python3 scripts/measure-tests.py warm --out-dir .measure-out --compile-first
python3 scripts/measure-tests.py focused --out-dir .measure-out -- test -p rushdino-server --test it -- security::cancellation --nocapture
```

The default is `cargo test --workspace --no-fail-fast`, with no added skips or filters. Arguments after the first `--` replace that command; a second `--` forwards libtest filters/options unchanged. Cargo owns execution, including doc-tests and test environments; the caller's environment is inherited.

Keep test-thread tuning machine-local. On the eight-logical-CPU, 16 GiB development
Mac, a warm full-suite ABBA trial (8, 16, 16, 8) kept every test and passed all four
runs; 16 threads saved 4.75% wall time with 0.325 GiB more mean peak process-tree
RSS. This checkout's gitignored `.cargo/config.toml` therefore sets
`[env] RUST_TEST_THREADS = { value = "16", force = false }`. An explicit environment
value or libtest `--test-threads` flag takes precedence; use 8 under memory pressure
or competing workloads. CI and other machines retain their own defaults until
measured there; do not copy this result into a shared fixed thread count.

Each label writes `<label>.log` (raw combined stdout/stderr) and `<label>.json` (command, wall seconds, Cargo status and per-target counts). `--compile-first` separately times the same Cargo build options with `--no-run`, without libtest arguments, in `<label>-compile.log` and the JSON `compile` field. A failed compile stops before execution and preserves its status; otherwise `secs` measures the subsequent Cargo invocation, including Cargo overhead and any remaining compilation, not just test-binary time.

Counts use the final libtest summary under each Cargo `Running`/`Doc-tests` heading so nested children are not double-counted. Missing summaries are recorded without changing Cargo's status. Keep Cargo's normal headings for counts: quiet output without headings is recorded as `unscoped_summaries` rather than guessed totals. Use a distinct label per measurement to retain earlier evidence.

Compare repeated warm runs of the same scope without simultaneous builds or test suites. Record compilation separately and do not call a cached rebuild a cold build. When consolidating tests, list each distinct failure mode and the surviving assertion before removing its old fixture; fewer test functions alone are neither a speedup nor evidence of equivalent coverage. Keep migration, restart, security and concurrency boundaries isolated where sharing their state would hide failures.
