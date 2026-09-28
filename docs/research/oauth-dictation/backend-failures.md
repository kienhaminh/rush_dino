# OAuth dictation backend failure modes

Before implementation, the isolated app-server runtime can fail in these ways:

- The host is not macOS, `sandbox-exec` is missing, or the Codex binary cannot be found or canonicalized. Availability must fail without starting a process.
- Configuration or credentials cannot be read, no connected OpenAI OAuth profile exists, the token is expired without a refresh token, refresh fails, or the refreshed token lacks a valid account claim. Errors must stay actionable and must not include credentials or raw provider responses.
- Profile selection changes or concurrent credential edits can cause refresh to use the wrong profile or overwrite unrelated credentials. The shared refresh lock and a fresh credentials read must cover the selected OAuth profile.
- The binary could read the operator's real home, Codex credentials, RushDino credentials, or workspace files if HOME/CODEX_HOME/TMPDIR, current directory, or Seatbelt roots are not isolated. The sandbox must grant only the canonical binary/toolchain and required TLS 443 networking, with ephemeral auth/config state.
- A spawned child or descendant can survive if only the direct process is stopped. The app-server process group must be killed on cancellation, socket closure, protocol failure, timeout, and normal finish.
- Bootstrap can hang waiting for initialize/login/realtime readiness, and a user can disconnect while bootstrap is pending. Bootstrap needs a 20-second deadline, and cancellation/drop must still kill the group and remove scratch state.
- The process can emit malformed, partial, oversized, or unbounded stdout lines and a large volume of notifications. JSON lines and buffered transcript data must have explicit limits; parse and I/O failures must terminate the runtime.
- The app-server can send server-originated RPC requests for approvals, tools, credential refresh, or other work. The client must reject every such request and terminate if a model turn or tool execution starts.
- Assistant/model transcript events can be mistaken for dictated user speech and inserted into the composer. Only transcript notifications explicitly marked with the user role may be forwarded; no assistant output is accepted.
- Realtime can send duplicate, empty, malformed, or excessive transcript text. Bound accepted text and preserve the final flag while keeping buffers bounded.
- Finish, cancel, timeout, process exit, and socket abandonment can race. Finish may drain final user transcript for only a short bounded interval and then stop; cancel must stop immediately; only one terminal event may be emitted.
- A session can run forever if no disconnect or completion arrives. Enforce a five-minute wall-clock maximum and terminate the process group at expiry.
- Stderr can contain OAuth tokens, SDP, or provider details. Drain it to avoid pipe deadlock without logging or surfacing its contents.
- SDP can be malformed or very large, and the returned answer can exceed limits. Reject oversized input and bound output before forwarding it.

- A Codex executable installed under `.codex/packages` must remain launchable through its exact executable read grant, while sibling credentials and configuration remain unreadable under the default-deny policy.
