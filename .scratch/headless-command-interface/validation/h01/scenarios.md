# H01 failure inventory and acceptance scenarios

Written before the worker prototype. This tests a disposable process seam; it does
not expose a production command or establish OS confinement (H02).

- A coding script must await read/edit/check host calls and emit the fixed fixture.
- Each invocation gets a new process/runtime: globals cannot survive between calls.
- Input/context and the rd API cannot be mutated; JSON is the only bridge value.
- Node, file, environment, network and module-loader APIs must be absent.
- Concurrent and unawaited host calls must settle before completion; IDs and outcomes
  are assigned/retained by the supervisor, including failures caught by the script.
- Infinite loops, endless microtasks, deep recursion, heap exhaustion, source/output
  overflow, too many admissions and unresolved promises must finish within bounds.
- A dead/crashed worker must not crash or hang its supervisor; the next fixture runs.
- Host waits must not consume continuous JS CPU budget; wall timeout still applies.
- Worker output is untrusted and bounded; partial or malformed IPC must fail closed.
- Record binary/source/lock hashes, host and toolchain, limits, case outcomes and replay.
- A locally built helper is not a signed/notarized package. Missing independent RSS
  or packaging/confinement proof remains an explicit M1 blocker.

## Review regressions (before corrections)

- SIGTERM of the Python supervisor during a CPU loop must reap its actual worker.
  Reviewer reproduced an orphan before the correction; SIGKILL is the H02 gate.
- `rd.call('fixture.write', null)` must produce a bounded protocol failure, then
  allow a subsequent case; reviewer reproduced an uncaught AttributeError.
- Heap/stack evidence must name the engine allocation/stack failure, not merely
  accept a CPU timeout. Two concurrent delayed calls must return distinct payloads
  correctly even when response order is reversed.
- A minimal real Axum/Tokio supervisor must answer concurrent health HTTP requests
  while supervising an infinite-loop child and kill/reap a worker past wall deadline.
  This is prototype server evidence, not production build_app integration.

- SIGTERM during pipe/selector setup must also reap the worker; the ownership guard
  must begin before spawn and survive cancellation before the event loop starts.
