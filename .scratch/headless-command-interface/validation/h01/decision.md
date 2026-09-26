# H01 engine/binding decision

Issue: #91. Baseline: `cff44b3` on `feat/headless-command-interface`.

**Engine feasibility passes on the recorded host; M1 remains gated by H02.**
This is validation evidence, not a shipped command runtime.

## Selected prototype

- Rust `rquickjs` 0.11.0 with `rquickjs-core`/`rquickjs-sys` 0.11.0.
- Bundled engine: QuickJS-NG 0.11.0 (`quickjs.h` version macros).
- macOS arm64; exact OS, Rust version and file hashes in [evidence.json](evidence.json).
- Apple clang 17.0.0 builds the bundled C engine. `otool -L` shows only
  `/usr/lib/libSystem.B.dylib`; no external QuickJS runtime installation is needed.
- Pinning the binding and lockfile makes this feasibility result repeatable; it is
  not a claim that this is the latest engine release or a security audit.

## Acceptance results

| Requirement | Result | Evidence |
| --- | --- | --- |
| Await real host read/edit/check, bounded JSON emit | PASS | `coding_fixture`: changes Python fixture from 41 to 42; separate interpreter checks it. |
| Fresh invocation state | PASS | `global_first`, `global_second`. |
| Immutable JSON context and input | PASS | `immutable_input`, `bridge_intrinsics_protected`. |
| No ambient FS/network/Node/env/modules | PASS at exposed JS API | `no_ambient_api`, `no_module_loader`; OS confinement is H02. |
| Bounded CPU loops and microtasks | PASS | Short and default 10-second deadlines; outer supervisor remains responsive. |
| Heap/stack exhaustion | PASS | 64 MiB engine heap / 512 KiB stack; failure is contained in worker. |
| Outstanding host promises and callback chains | PASS | Concurrent calls, reversed distinct delayed responses, unawaited calls and callback chains settle before completion. |
| Unresolved promise/host operation | PASS | Outer deadline kills worker, records unknown unsettled host receipt. |
| Worker crash cannot take down Python supervisor | PASS | SIGKILL followed by successful fresh fixture in the same supervisor. |
| Caught host failure remains visible | PASS | Separate supervisor receipt records failed call despite handled script output. |
| Input/output/admission/recursion bounds | PASS | Source, emit, admissions and nested-script cases. |
| Malformed IPC and supervisor SIGTERM | PASS | Invalid argument shape becomes protocol failure; SIGTERM reaps the worker. |
| Supervising server responsiveness | PASS in prototype | Current-thread Axum/Tokio supervisor serves concurrent health requests during CPU exhaustion; wall deadline kills/reaps unresolved worker; memory/stack failures followed by a fresh success. |
| Reproducible artifact and replay | PASS | 29 cases, source/lock/binary hashes and replay below. |
| Production packaging/confinement | BLOCKED on H02 | Only a local Mach-O helper has been built, not a signed/notarized app helper. |

The supervisor samples RSS independently at 128 MiB and enforces a wall deadline.
RSS sampling is not a hard kernel address-space guarantee. Passing engine heap
exhaustion does not establish resistance to a native engine vulnerability.

## Limits and integration decision

Retain the proposed defaults for source (64 KiB), JS heap (64 MiB), inline emitted
output (32 KiB), admissions (64), and continuous execution (10 seconds). Use a
512 KiB JS stack for the next implementation gate. Ordinary fixture work fits those
limits. Host waits are excluded from the continuous execution clock; the entire
invocation still needs the task wall deadline.

Production integration must place the helper under the H02 backend, make the real
Rust supervisor own authorization and durable receipts, validate every IPC frame,
and keep outputs/artifacts within task limits. The Python supervisor and fixture
commands are disposable validation components. The standalone
Axum/Tokio supervisor proves responsiveness at the same process seam; it is not
RushDino build_app integration, durable production recovery or desktop packaging.

## Replay and checks

From the worktree root:

```sh
cargo build --manifest-path scripts/headless-js-worker/Cargo.toml --locked
python3 scripts/headless-js-worker/probe.py \
  --output .scratch/headless-command-interface/validation/h01/evidence.json
cargo clippy --manifest-path scripts/headless-js-worker/Cargo.toml --locked -- -D warnings
cargo fmt --manifest-path scripts/headless-js-worker/Cargo.toml -- --check
```

Check `passed: true`, every case's `passed` field, and the retained mandatory receipts.
Evidence uses synthetic data and a temporary runtime home. No operator state is read.
