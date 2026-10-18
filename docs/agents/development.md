# Development procedures

## Worktrees and build isolation

- Keep at most five active worktrees. Give every checkout its own `target/`; parallel builds cannot share one because they overwrite workspace-crate artifacts. The local, gitignored `.cargo/config.toml` uses `sccache` as `rustc-wrapper`; install `sccache` before building.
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
- Build with the configured profile and features. Per-command `--features`, `RUSTFLAGS`, or `CARGO_INCREMENTAL` creates another artifact set.
- A `Cargo.lock` change leaves an old artifact set. Remove it with `scripts/prune-target.sh`; `scripts/prune-target.sh install` installs hooks once per clone, and they prune on merges, checkouts, or rebases that change `Cargo.lock`. Run `cargo clean` after a Rust toolchain upgrade.

## Dead-code analysis

- `python3 scripts/deadcode.py --build` finds unused dependencies, unreferenced public items, uncompiled Rust files, and unmentioned scripts. It requires `cargo-machete`, installable with `cargo install --locked cargo-machete`.
- Before removing findings, run `--full` for per-symbol Rust references and Swift analysis with periphery 3.8.0. Set `RUST_ANALYZER="rustup run 1.98.0 rust-analyzer"`; older versions miss method calls. Let the compiler confirm Rust removals, and record kept findings with reasons in `.config/deadcode.toml`.

## Focused development tools

- Use Bun for the `web/` and `landing/` TypeScript projects: install with `bun install --frozen-lockfile` inside the project, and run package scripts with `bun run <script>`. Run a standalone TypeScript source with `bun run path/to/file.ts`.
- For changes affecting boot time, memory, or turn latency, run `python3 scripts/benchmark.py` before and after, then compare with `--compare <earlier results.json>`. It uses a disposable home and mock LLM.
- For macOS live development, `./scripts/dev-watch.sh` rebuilds and reloads when `macos/Sources` changes.
