# H07 artifacts E2E flake (ConnectionReset), 2026-09-27

Base: origin/dev dbfadf66. Test: `crates/cli/tests/artifacts.rs`.
Loop driver: `loop.sh <n> <log>` runs the built test binary
(`target/debug/deps/artifacts-*`, same as `cargo test -p rushdino-cli --test artifacts -- --test-threads=1`) n times.

## Root cause

A task-token request to `/api/commands/v1/invoke` is bounded only by axum's
implicit 2 MiB `Bytes` limit. On the 3 MiB A10 body, axum answers 413 after
reading 2 MiB; hyper 1.8.1 then makes a single drain attempt
(`proto/h1/conn.rs:848 poll_drain_or_close_read`) and closes the socket with
the rest unread. The kernel answers with RST, and the client, still writing
the body, fails with `hyper::Error(BodyWrite, ConnectionReset)` instead of
reading the 413. Whether the client finishes writing first is a timing race,
so load changes the rate. The operator (HMAC) path has the same defect at
1 MiB and also answered 400 instead of 413. The axum 413 was plain text, not
a command envelope. Other candidates are in `causes.md`.

## Fix

`body_limit_middleware` (outside auth and rate limiting) buffers every body
up to 2 MiB, the limit the task path and HMAC-disabled routes already had; the
HMAC path rises from 1 MiB and now answers 413 instead of 400. A larger body is
read to its end, up to 32 MiB, then refused with a typed `payload_too_large`
envelope, so the socket closes with nothing unread. Bodies over 32 MiB are
still closed unread (deliberate bound). The E2E now asserts the typed error on
the 3 MiB body and on a 12 MiB body.

A throttled chunked body (pause after 2.25 MiB) did not reset before the fix:
the client had nothing in flight when the server closed, so it read the plain
413. The reset needs the client to still be writing, which is why a
continuous 12 MiB body is the stronger repro.

## Rates

| Run | Code | Log | Result |
|-----|------|-----|--------|
| idle, 3 MiB case, 40 runs | before | before-idle.log | 32 pass / 8 fail (20%), all `BodyWrite ConnectionReset` |
| coordinator report, `cargo test --workspace` (not re-measured) | before | - | 2 fail of 4 |
| original test, 4 parallel loops × 8 | before | before-parallel-*.log | 30 / 32 pass, 2 `BodyWrite ConnectionReset` |
| idle, new 12 MiB case, 10 runs | before (test changed, server not) | before-12mib.log | 0 pass / 10 fail: 5 reset, 5 untyped plain-text 413 |
| idle, 40 runs | after | after-idle.log | 40 / 40 pass |
| while `cargo test --workspace` runs, 15 runs | after | after-load.log, after-workspace-test.log | 15 / 15 pass; workspace exit 0 |
| 4 parallel loops × 8 | after | after-parallel-*.log | 32 / 32 pass |
