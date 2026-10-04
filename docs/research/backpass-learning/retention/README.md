# Configurable Epoch retention verification

The desktop Settings screen offers Forever, 30/90/180/365-day presets and custom whole days (0–36,500). The default is 0 (Forever). Saving affects the next daily/startup sweep; it does not trigger immediate deletion.

`epoch-retention.json` is the output of the signed HTTP E2E. It records disabled cleanup, a 45-day preview, cleanup and a repeated idempotent cleanup, alongside the protected Epoch IDs. The fixture uses disposable SQLite storage with aged snapshots, current/recent/protected history, Plan/task/Variant references, trace evidence, three Learning evidence stores, and a captured/reused digest. It checks config compatibility, persistence and invalid input too.

Run the test from the worktree:

```sh
cargo test -p rushdino-server --test it epoch_retention::
```

Its fresh artifact is `target/tmp/epoch_retention.json`. The native smoke additionally saves custom 45-day and Forever values through the same API the Settings UI uses:

```sh
./scripts/build-and-run.sh smoke
```

The six PNGs show the actual native settings view in dark/light modes with 0, 45 and 90 days loaded from configuration. Re-render with:

```sh
RUSHDINO_RETENTION_ARTIFACT_DIR="$PWD/docs/research/backpass-learning/retention" ./scripts/build-and-run.sh smoke
```

`performance.json` and `PERFORMANCE.md` record a short before/after debug benchmark, its reproduction parameters and limits. `verification.json` records the final checks and artifact hashes. All runtime verification uses disposable homes; no operator Epoch data is deleted.
