# H07 artifacts E2E flake: candidate causes

Failing call: A10.body-limit, `Http::send` of a 3 MiB body to `/api/commands/v1/invoke`
with a task token, panicking at `expect("http send")` with
`hyper::Error(BodyWrite, Os { code: 54, ConnectionReset })`.

| # | Candidate | Verdict | Evidence |
|---|-----------|---------|----------|
| 1 | Server replies 413 after reading only its limit (axum default 2 MiB via `Bytes`), hyper makes one drain attempt (`poll_drain_or_close_read`, hyper 1.8.1 `proto/h1/conn.rs:848`) and closes with unread bytes; the kernel sends RST, which the client sees while still writing the body | **Root cause** | Error kind is `BodyWrite` (client still sending); 8/40 idle and 10/10 with the 12 MiB case pre-fix, 0 failures in 87 runs post-fix (40 idle, 32 parallel, 15 under workspace load) |
| 2 | Keep-alive / pooled connection reuse | Ruled out | `Http` builds a fresh `reqwest::Client` per helper; failure is on write of this request's body, not on a stale pooled socket |
| 3 | Port collision (`free_port` binds then drops) | Ruled out | A collision fails at `bind server port` or on connect at startup, not mid-body on one request after dozens succeed |
| 4 | RUSHDINO_HOME collision between parallel tests | Ruled out | Each test uses its own tempdir; failure is a TCP reset, not a DB/file error |
| 5 | Timeouts under load | Ruled out | No client or server timeout involved; error is ECONNRESET, load only widens the race window in #1 |
| 6 | HMAC path (operator) with 1 MiB `to_bytes` and 400 | Same bug, different route | Same close-with-unread-bytes; also wrong status. Covered by the same fix |
