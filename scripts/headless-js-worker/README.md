# H01: QuickJS worker feasibility

Disposable validation for issue #91. This standalone Cargo workspace does not
register production commands, start the RushDino server or access operator state.

```sh
cargo build --manifest-path scripts/headless-js-worker/Cargo.toml --locked
python3 scripts/headless-js-worker/probe.py \
  --output .scratch/headless-command-interface/validation/h01/evidence.json
cargo clippy --manifest-path scripts/headless-js-worker/Cargo.toml --locked -- -D warnings
```

The Python supervisor creates a temporary coding fixture, launches a fresh Rust
helper for each case, and services asynchronous JSON host-call frames. The fixture
adapter actually edits a file and runs a Python assertion in a separate process.
There is no model/provider call or production command authorization in this gate.

The worker embeds pinned `rquickjs`/`rquickjs-sys` 0.11.0, bundling QuickJS-NG 0.11.0.
No Node runtime or QuickJS libc/modules are installed in the JS context. The native
bridge lives in a closure inaccessible to the script. Input/context and bridge
intrinsics are frozen. Every process handles one invocation, then exits.

JS `rd.call` returns typed JSON outcomes. The supervisor assigns its own child
request IDs and keeps every receipt; failure evidence is independent of script
output. Pending calls and promise callbacks drain before completion. Unresolved
promises, crashes and deadlines have separate observable results. These are fixture
receipts, not durable production receipts.

Limits: 64 KiB UTF-8 source, 64 MiB QuickJS heap, 512 KiB JS stack, 32 KiB emitted
output, 64 host calls, 10 seconds continuous execution. The interrupt clock restarts
after a host response; an outer wall deadline bounds the entire invocation. The
supervisor independently samples RSS against 128 MiB and kills overdue workers.
Sampling is not a kernel memory-reservation guarantee.

`evidence.json` includes source, lockfile and binary hashes, versions, case results,
receipts and limits. Timings and binary hashes can vary with host/build paths.
Only synthetic data is recorded; temporary runtime homes are deleted.

`--serve` starts a disposable single-threaded Axum/Tokio supervisor on a random
loopback port. The replay polls its real `/health` endpoint concurrently with runaway
worker execution, then verifies wall-timeout reaping and subsequent requests. This
mode is a validation endpoint with one worker slot, not a production authenticated API.
SIGTERM cleanup and malformed IPC also have process-level regression cases.

## Decision boundary

This validates the engine/binding and pipe bridge on the recorded macOS arm64 host.
A supported confinement backend and signed/notarized helper packaging remain H02
requirements. The prototype must not become a production fallback when confinement
is unavailable. Production admission, grants, durable artifacts/receipts, complete
IPC hardening, Axum integration and task cancellation belong to later tickets.

Primary references: [binding source](https://github.com/DelSkayn/rquickjs/tree/v0.11.0),
[binding API](https://docs.rs/rquickjs/0.11.0/rquickjs/struct.Runtime.html),
[QuickJS-NG](https://github.com/quickjs-ng/quickjs/tree/v0.11.0).
