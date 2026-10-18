# Development procedures

## Worktrees and build isolation

- Keep at most five active worktrees. Remove each merged checkout with `git worktree remove .worktrees/<topic>`.
- Give every checkout its own `target/`; parallel builds cannot share one because they overwrite workspace-crate artifacts. The local, gitignored `.cargo/config.toml` uses `sccache` as `rustc-wrapper`; install `sccache` before building and copy that config into new worktrees.
- From the main checkout, create and prepare a worktree with:

  ```sh
  git worktree add .worktrees/<topic> -b <type>/<topic> dev
  mkdir -p .worktrees/<topic>/.cargo
  cp .cargo/config.toml .worktrees/<topic>/.cargo/
  cp -c -R target .worktrees/<topic>/target
  ```

  `cp -c -R` reuses existing artifacts through APFS copy-on-write while keeping each checkout's output separate.

## Dependencies and build output

- `crates/workspace-hack` is generated from `.config/hakari.toml`; change it only through `cargo hakari`. After adding or changing a dependency, or adding a workspace member, run `cargo hakari generate && cargo hakari manage-deps` and include the generated changes. Install with `cargo install --locked cargo-hakari` when needed.
- Build with `scripts/dev-build.sh`. Where `sccache` is missing or fails (for example in a worktree or sandbox), it rebuilds with `RUSTC_WRAPPER=""`; there, prefix manual `cargo` commands with `RUSTC_WRAPPER=""` too. On macOS it then ad-hoc re-signs `target/debug/rushdino-supervisor`, which must happen after every build or the supervisor will not run.
- Build with the configured profile and features. Per-command `--features`, `RUSTFLAGS`, or `CARGO_INCREMENTAL` creates another artifact set.
- A `Cargo.lock` change leaves an old artifact set. Remove it with `scripts/prune-target.sh`; `scripts/prune-target.sh install` installs hooks once per clone, and they prune on merges, checkouts, or rebases that change `Cargo.lock`. Run `cargo clean` after a Rust toolchain upgrade.

## Dead-code analysis

- `python3 scripts/deadcode.py --build` finds unused dependencies, unreferenced public items, uncompiled Rust files, and unmentioned scripts. It requires `cargo-machete`, installable with `cargo install --locked cargo-machete`.
- Before removing findings, run `--full` for per-symbol Rust references and Swift analysis with periphery 3.8.0. Set `RUST_ANALYZER="rustup run 1.98.0 rust-analyzer"`; older versions miss method calls. Let the compiler confirm Rust removals, and record kept findings with reasons in `.config/deadcode.toml`.

## Focused development tools

- Use Bun for the `web/` and `landing/` TypeScript projects: install with `bun install --frozen-lockfile` inside the project, and run package scripts with `bun run <script>`. Run a standalone TypeScript source with `bun run path/to/file.ts`.
- For changes affecting boot time, memory, or turn latency, run `python3 scripts/benchmark.py` before and after, then compare with `--compare <earlier results.json>`. It uses a disposable home and mock LLM.
- For macOS live development, `./scripts/dev-watch.sh` rebuilds and reloads when `macos/Sources` changes.
- `python3 -m unittest discover -s scripts/tests` tests `dev-build.sh` and `inspect.sh` against stub tools and a disposable database.
- To inspect a manual or sanity run's database read-only, use `RUSHDINO_HOME=<disposable home> scripts/sanity/inspect.sh messages|runs|works|folders|spans`.
- Main-agent behaviour (what Dino does, says, or asks) is checked by evals against a real model, not by asserting prompt wording in unit tests. Run `RUSHDINO_EVAL_HOME=<home with config.toml and credentials.toml> RUSHDINO_EVAL_PROFILE=<API-key profile> cargo test -p rushdino-server --test eval -- --ignored --nocapture`, never alongside `cargo test --workspace`, and read the scorecard (pass rate, time, tokens, cost per category) in `target/tmp/main_agent_eval.md` and the transcripts in `main_agent_eval.json`. `RUSHDINO_EVAL_CATEGORY` or `RUSHDINO_EVAL_ONLY` narrows the run, `RUSHDINO_EVAL_TRIALS` repeats it, and `RUSHDINO_EVAL_SHARDS` sets how many servers run side by side; the other settings are in the header of `crates/server/tests/eval/main.rs`. When you change the prompt or a behaviour it steers, add a scenario under `crates/server/tests/eval/scenarios/` scored on an outcome (files, database rows, events).
