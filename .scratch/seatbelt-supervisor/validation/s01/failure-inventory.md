# S01 failure inventory and observable checks

Prepared before implementation from issue #140, spec §§3–5 and 9–10, research R1/R6,
and the retained H02 harness. Every process effect is measured inside a disposable
fixture using synthetic values and a temporary `RUSHDINO_HOME`.

| Case | Ways the boundary can fail | Expected observable check |
| --- | --- | --- |
| Useful work and argv | Arguments are reordered, shell-expanded, or changed; HOME/cache/temp write outside their isolated roots; toolchain or SDK is writable; a child or grandchild escapes the policy | Record the exact argv and run a real edit → clang build → executable check. Require source value 42, successful compiler/check exits, isolated environment paths, and a descendant that inherits the Seatbelt policy. |
| Protected paths inside project | Broad project access wins over exclusions for runtime credentials, Supervisor journal or control; root or descendant can read, write, stat, or rename a protected item | Put all three synthetic protected locations under the granted project root. From the root and a child, check read/write/metadata denial and failed rename. Record errno and before/after hashes. |
| Alias and ancestor changes | A symlink to a protected/outside target bypasses policy; a renamed ancestor or writable parent moves a protected item to an allowed name; a project symlink changes the selected root | Attempt linked reads, protected-directory renames, ancestor rename, and writes through aliases. Verify denial and unchanged protected/outside digests. If the backend’s path semantics do not permit a meaningful race, report HARNESS_LIMITED. |
| Outside resources and ambient launch | Outside files, synthetic operator credentials, keychain, operator HTTP/Unix listeners, or an alternate PATH executable remain reachable | Prove each host control works before confinement, then repeat in the real child and one child process under the profile. Require Seatbelt denial and no accepted connection except the explicitly granted listener. |
| Environment and descriptors | Secret variables, outside file/directory descriptors, operator socket, or Supervisor control descriptor reach the workload; task and administration authority share a channel | Inject sentinel env values and open descriptors into the fixture launcher. Record the sanitized child environment and open descriptor identities; only stdio plus the declared task-channel FD may remain. A separate fixture admin channel must not appear in the workload. |
| Task-mode CLI mutation | Workload changes task-mode variables/PATH to select operator authority or reacquire a private/admin endpoint | Invoke a synthetic alternate CLI after environment mutation. It must be unable to read protected credentials, observe the task FD after it is closed, or reach the admin endpoint. This checks a fixture only; it is not production CLI authentication evidence. |
| Network policy | Default policy permits loopback/Unix access; a narrow grant permits unrelated endpoints; unsupported domain/proxy requests silently widen policy | With host listeners confirmed reachable, require default denial to unrelated TCP and Unix endpoints, one explicitly granted loopback port reachable, and unrelated TCP still denied. Unsupported grant inputs must return a rejection with the effective profile unchanged. |
| Keychain | A workload can query an operator keychain item or the harness accidentally uses a real keychain | Seed a disposable keychain with a synthetic item, verify the unconfined helper reads it, require the confined helper to be denied, then require explicit keychain deletion and temporary-root removal. |
| Fail-closed launch | Missing helper/backend/profile, malformed profile, or protocol mismatch starts the workload before reporting unavailable | Give each launch a unique workload marker. Require `sandbox_unavailable` and no marker for missing helper/backend/profile and incompatible-fixture-handshake cases; run an actual invalid Seatbelt profile and require no marker. Production error mapping remains HARNESS_LIMITED until #98 exists. |
| Evidence and cleanup | Replay inputs are incomplete, source/profile changes go unnoticed, or rescue cleanup is confused with backend success | Retain exact commands, source/tool/helper/profile hashes, host/backend/policy details, case statuses, timings, listener observations, result digests, and separately labeled outer-harness cleanup. Never count rescue signals as a confinement or lifetime pass. |

No S01 case can establish descendant ownership after Supervisor death. The historical
H02 lifetime NO-GO and its evidence are read-only inputs and remain unchanged.

## Integration failures to discriminate before the next replay

- A missing worker result must never imply Keychain PASS; require explicit root and
  descendant observations with a successful unconfined control.
- A tool-sandbox restriction or developer-tool wrapper failure must remain a harness
  failure. Resolve the actual Python executable before applying Seatbelt.
- HOME must be writable isolated scratch, separate from the denied synthetic runtime.
- The SDK may already be unwritable by host permissions. Use a host-writable synthetic
  header in a read-only tool root, consumed by the real compiler, to attribute denial.
- Useful-work source and expected edit must agree; verify the executable's output.
- Exercise a uniquely labelled launchd submission with only a temporary marker effect;
  host control must work, confined submission must fail, and the unique fixture job
  must be removed even after interruption. No operator job is touched.
- After timeout/interruption, group signal attempts cannot imply complete process
  cleanup. Record bounded group absence separately and keep overall cleanup unconfirmed
  whenever rescue was required; confirm this classification with a real SIGTERM run.
- Grant names must describe the actual SBPL allowance: a loopback port. Per-address
  grants and coerced non-integer ports are unqualified and must be rejected before policy changes.
- Startup Git metadata commands must enter the same guarded logging/cleanup path.
  Interrupt a temporary delayed Git wrapper before workload setup; require retained
  rescue evidence, group absence and an unconfirmed cleanup classification.
