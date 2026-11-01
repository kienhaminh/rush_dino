# Development procedures

## Worktrees and build isolation

- Keep at most two linked worktrees, counting every entry of `git worktree list` besides the main checkout, Claude Code's `.claude/worktrees/` included. Before creating a third, remove a clean, merged one (`gc.sh --into dev`, or `git worktree remove` for one the scripts did not make) or work in an existing one. Give every checkout its own `target/`; parallel builds cannot share one because they overwrite workspace-crate artifacts. The local, gitignored `.cargo/config.toml` uses `sccache` as `rustc-wrapper`; install `sccache` before building.
- Manage worktrees with `scripts/worktree/`. They live in `.rushdino/worktrees/<name>`, beside the server's environments, and every script also works from inside a worktree:

  ```sh
  scripts/worktree/create.sh <type>/<topic> --base origin/dev  # create or reopen; prints the path
  scripts/worktree/setup.sh <path>                             # rerun the setup hook
  scripts/worktree/start.sh <configuration> --worktree <path>  # run a .claude/launch.json server
  scripts/worktree/status.sh                                   # name, branch, clean, merged, owner
  scripts/worktree/remove.sh <type>/<topic>                    # refuses uncommitted work; keeps the branch
  scripts/worktree/gc.sh --into dev                            # remove clean worktrees whose commits are in dev
  ```

- `create.sh` copies the gitignored files listed in `.worktreeinclude` (the cargo config and `.env` files), then runs `.rushdino/hooks/worktree-setup`. The hook clones `target/` through APFS copy-on-write, keeping each checkout's output separate, and installs `web/` dependencies. The server prepares every environment worktree the same way before `[setup] run`, with the hook under the setup fence and timeout. Claude Code reads the same `.worktreeinclude` and `.claude/launch.json`.
- Each `.claude/launch.json` configuration reads its port as `${PORT:-<default>}`; `start.sh` picks a free `PORT` when the default is busy and refuses a configuration that writes the port literally in `runtimeArgs` or `env`.
- `remove.sh` and `gc.sh` touch only worktrees `create.sh` made; remove an environment with `rushdino env rm`. Branches stay unless `--delete-branch`/`--delete-branches`, which delete only branches merged into `--into`.

## Dependencies and build output

- `crates/workspace-hack` is generated from `.config/hakari.toml`; change it only through `cargo hakari`. After adding or changing a dependency, or adding a workspace member, run `cargo hakari generate && cargo hakari manage-deps` and include the generated changes. Install with `cargo install --locked cargo-hakari` when needed.
- Build with `scripts/dev-build.sh`. Where `sccache` is missing or fails (for example in a worktree or sandbox), it rebuilds with `RUSTC_WRAPPER=""`; there, prefix manual `cargo` commands with `RUSTC_WRAPPER=""` too. On macOS it then ad-hoc re-signs `target/debug/rushdino-supervisor`, which must happen after every build or the supervisor will not run.
- Build with the configured profile and features. Per-command `--features`, `RUSTFLAGS`, or `CARGO_INCREMENTAL` creates another artifact set.
- Cargo never removes artifacts the build no longer uses. After each successful build, `dev-build.sh` runs `scripts/prune-target.sh stale`, which deletes workspace crates' `target/debug/deps` artifacts older than `PRUNE_STALE_DAYS` days (default 3, `0` turns it off) whose unit the workspace build no longer lists. Third-party artifacts stay: cargo never rewrites a fresh unit, so an old mtime does not mean unused. Workspace test binaries and check/clippy metadata are not in the list, so ones older than the cutoff rebuild on the next `cargo test` or `clippy`. APFS clones keep mtimes, so a new worktree's artifacts start old; the build's list is what keeps them. The step holds the build lock while deleting and skips while another build holds `target/debug`.
- A `Cargo.lock` change leaves an old artifact set. Remove it with `scripts/prune-target.sh`; `scripts/prune-target.sh install` installs hooks once per clone, and they prune on merges, checkouts, or rebases that change `Cargo.lock`. Run `cargo clean` after a Rust toolchain upgrade.

## Dead-code analysis

- `python3 scripts/deadcode.py --build` finds unused dependencies, unreferenced public items, uncompiled Rust files, and unmentioned scripts. It requires `cargo-machete`, installable with `cargo install --locked cargo-machete`.
- Before removing findings, run `--full` for per-symbol Rust references and Swift analysis with periphery 3.8.0. Set `RUST_ANALYZER="rustup run 1.98.0 rust-analyzer"`; older versions miss method calls. Let the compiler confirm Rust removals, and record kept findings with reasons in `.config/deadcode.toml`.

## Focused development tools

- Use Bun for the `web/` and `landing/` TypeScript projects: install with `bun install --frozen-lockfile` inside the project, and run package scripts with `bun run <script>`. Run a standalone TypeScript source with `bun run path/to/file.ts`.
- `web/` type checks with TypeScript 7's native `tsc` (`@typescript/native`, `bun run typecheck` runs `tsc -b`). TypeScript 7 ships no JS API, so the `typescript` package is aliased to `@typescript/typescript6` for typescript-eslint; its compiler is `tsc6`. [`tsrs`](https://github.com/oxc-project/tsrs), the experimental Rust port, is installed for comparison: `bunx tsrs -b`.
- For changes affecting boot time, memory, or turn latency, run `python3 scripts/benchmark.py` before and after, then compare with `--compare <earlier results.json>`. It uses a disposable home and mock LLM.
- Default local development uses `./scripts/build-and-run.sh` (also `./scripts/dev-watch.sh`) to build/start the Rust backend and run `bun run dev` in `web/`. Open the one-time launch link it prints (through the gateway to Vite at `http://127.0.0.1:5173`; ADR 0063). Only Rust build inputs under `crates/`, `scripts/headless-js-worker`, and Cargo/toolchain configuration trigger a backend rebuild/restart; a failed rebuild keeps the old backend alive, and Bun/Vite stays running. `build` explicitly builds the production web bundle and Rust workspace without starting services. The session uses one disposable home across backend restarts; set `RUSHDINO_HOME` explicitly to reuse a development home. Use `RUSHDINO_PORT` / `RUSHDINO_WEB_PORT` / `RUSHDINO_WEB_VITE_PORT` for the backend / gateway / Vite ports. The managed gateway selects a free loopback port unless explicitly configured; the backend's built-in web listener is disabled for development. Ctrl+C stops both services and an active build. See `web/README.md` to use Vite with an existing backend.
- For macOS live development, `./scripts/dev-watch.sh --macos` rebuilds and reloads when `macos/Sources` changes; native build modes use `./scripts/build-and-run.sh --macos [mode]`.
- `python3 -m unittest discover -s scripts/tests` tests the web launcher, `dev-build.sh` and `inspect.sh` against stub tools and a disposable database.
- To inspect a manual or sanity run's database read-only, use `RUSHDINO_HOME=<disposable home> scripts/sanity/inspect.sh messages|runs|works|folders|spans`.
- Integration tests that run script Workflows, Task processes or environment services need the Supervisor. On macOS they use the signed `rushdino-supervisor` (build it first with `cargo build -p rushdino-supervisor`); on Linux `cargo test -p rushdino-server --test it` builds and uses `rushdino-supervisor-test`, the unconfined test backend (ADR 0062), so `support::supervisor_helper()` is the one place tests find the helper. Tests that need another macOS facility are ignored or compiled out elsewhere with the reason; [tech debt](../tech-debt.md) lists them.
- Main-agent behaviour (what Dino does, says, or asks) is checked by evals against a real model, not by asserting prompt wording in unit tests. Run `RUSHDINO_EVAL_HOME=<home with config.toml and credentials.toml> RUSHDINO_EVAL_PROFILE=<API-key profile> cargo test -p rushdino-server --test eval -- --ignored --nocapture`, never alongside `cargo test --workspace`, and read the scorecard (pass rate, time, tokens, cost per category) in `target/tmp/main_agent_eval.md` and the transcripts in `main_agent_eval.json`. `RUSHDINO_EVAL_CATEGORY` or `RUSHDINO_EVAL_ONLY` narrows the run, `RUSHDINO_EVAL_TRIALS` repeats it, and `RUSHDINO_EVAL_SHARDS` sets how many servers run side by side; the other settings are in the header of `crates/server/tests/eval/main.rs`. When you change the prompt or a behaviour it steers, add a scenario under `crates/server/tests/eval/scenarios/` scored on an outcome (files, database rows, events).
