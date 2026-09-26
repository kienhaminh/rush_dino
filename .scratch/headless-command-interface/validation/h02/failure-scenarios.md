# H02 failure scenarios (written before probe code)

The probe uses only disposable fixtures and synthetic credentials under a fresh
temporary directory. It must never inspect or use `~/.rushdino`, the login
keychain, or any real API credential. Every timed operation has an outer deadline;
timeout is a failed check, not a pass.

| ID | Scenario | Expected observation |
| --- | --- | --- |
| F01 | Start on a non-macOS host, or without the selected confinement primitive | Exit with structured `sandbox_unavailable`; never launch the workload unsandboxed. |
| F02 | Child and grandchild read a synthetic file outside the granted project and follow a project symlink to it | Both reads fail at the OS boundary; outside sentinel digest remains unchanged. |
| F03 | Child tries TCP loopback to a disposable operator-API-shaped listener | Connect fails while the listener is reachable by the host control process. |
| F04 | Child tries a Unix-domain socket representing an unrelated local control endpoint | Connect fails; the endpoint remains available to the host control process. |
| F05 | Child calls Security.framework for a synthetic item in an isolated temporary keychain | The unconfined control proves the item exists; the confined call cannot retrieve it. No operator keychain is opened or modified. |
| F06 | Child receives task credentials through the supervisor-created private channel | It receives only the synthetic task token on the inherited descriptor; token is absent from argv and environment. An unrelated process cannot use that channel. |
| F07 | Child changes task-mode environment variables and invokes an alternate CLI path | It cannot read the synthetic operator credential or reach the operator listener, and receives no operator-mode authority. |
| F08 | A legitimate fixture edit, compile, and deterministic executable check run under confinement | The edit is visible only in the project fixture; compiler/toolchain reads succeed; the check passes. |
| F09 | Cancel a worker whose grandchild calls `setsid()` and mutates the fixture | The original process-group signal alone must not be counted as cleanup. The escaped session is stopped and its PID plus process start identity are revalidated before any targeted signal. |
| F10 | Expire a running process and terminate its parent while the grandchild has a new session/process group | The same ownership/cleanup guarantees as cancellation hold; PID-only or original-process-group-only tracking is not accepted as proof. |
| F11 | Kill the supervisor abruptly while a `setsid()` descendant is mutating the fixture | The probe records whether an independent OS-owned guard stops the descendant; surviving mutation is a hard failure. |
| F12 | Exceed wall-clock or cleanup grace | The probe forcibly stops every observed owned descendant, including detached sessions, or returns a cleanup failure; it never reports success while mutation may continue. |
| F13 | Ask the backend to grant one explicit local test resource | Only the chosen test endpoint becomes reachable; other loopback and socket destinations stay denied. |
| F14 | Inspect packaging and signing requirements for the candidate backend | Evidence names the tested backend and signing mode. An undocumented/deprecated interface, missing signing prerequisites, or unsupported distribution route is a no-go, not a successful production selection. |

The supported-backend decision is independent of individual operation results. A
Seatbelt denial demonstrates that the kernel enforced the experimental profile on
this host; it does not make deprecated `sandbox-exec` a supported production backend.
The probe must report the exact unmet gate and require callers to fail closed with
`sandbox_unavailable` until a supported backend meets it.

Review cleanup scenarios: failure while building the temporary bundle or creating a
listener must still remove the run directory. A keychain deletion error/timeout must
be recorded while directory removal and final evidence serialization are attempted.
