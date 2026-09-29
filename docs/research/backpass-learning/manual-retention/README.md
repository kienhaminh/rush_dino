# Manual Epoch cleanup and current status

Settings → Epoch retention now includes Refresh and Clean up now. Cleanup uses the saved policy. Current total/protected/eligible Epoch counts, retained/eligible history counts, snapshot payload bytes and the latest cleanup time/counts are shown together. POST returns updated current counts and stores its cleanup summary transactionally. Refresh never overwrites that summary. Disabled retention does not delete records or replace the last result.

The button is disabled for pending retention changes, stale/failed status, a policy mismatch, an operation in progress, Forever or no eligible records. History-only cleanup is supported. Byte counts describe stored snapshot content; freed SQLite pages may be reused without shrinking the database file.

## Verification

- `cargo check --workspace` and `cargo clippy --workspace -- -D warnings` passed.
- `cargo test --workspace`: 563 passed, 2 ignored.
- Focused `cargo test -p rushdino-server --test it epoch_retention::`: passed. Covers current statistics, unique protections, UTF-8 byte counts, summary persistence on reopened SQLite storage, disabled/zero-row behavior and rollback after an injected DELETE failure.
- `swift test --package-path macos`: 108 passed.
- `./scripts/build-and-run.sh smoke`: passed. Exercises typed cleanup/refresh APIs against the live disposable server, last-result reload, disabled behavior, Settings refresh failure with a wrong HMAC key, and recovery with the correct key.

`epoch-retention.json` is the API E2E artifact. It shows 13 Epochs / 4 history entries before cleanup and 11 / 3 after, while protecting 9 distinct Epochs. The later forced failure retains its Epoch, history and previous cleanup summary. These numbers are test fixtures, not operator data.

The six PNGs render the actual SwiftUI settings view with disabled, before-cleanup and after-cleanup reports from the E2E artifact in dark/light modes. They use fixture reports without a live UI connection; the Refresh button is disabled in those captures. Regenerate the artifact, copy `target/tmp/epoch_retention.json` here, then render:

```sh
RUSHDINO_RETENTION_ARTIFACT_DIR="$PWD/docs/research/backpass-learning/manual-retention" ./scripts/build-and-run.sh smoke
```

`performance.json` and `PERFORMANCE.md` contain a short debug runtime comparison and its limits. All runtime verification uses disposable homes; no operator Epoch data was removed. Exact source and artifact hashes are recorded in `verification.json`.
