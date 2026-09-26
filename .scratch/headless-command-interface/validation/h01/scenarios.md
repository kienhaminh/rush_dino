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
