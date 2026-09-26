# Seatbelt-label gate 1: label loss

Date: 2026-09-26. **PASS for gate 1 only.** No tested path produced a live process
without the domain label or a process outside the domain. This is one profile, one
Sandbox MAC payload and one run per case. It is not a PASS for the candidate: the later
cases in [failure-inventory.md](failure-inventory.md) are not run, and owner loss
follows the #139 adoption decision.

Host: macOS 26.5.2 (25F84), arm64. Evidence: [20260926T110138Z/manifest.json](20260926T110138Z/manifest.json)
with [SHA256SUMS](20260926T110138Z/SHA256SUMS). Replay: `python3 scripts/headless-lifetime/label/gate1.py`.

| Case | Result |
| --- | --- |
| control | `/bin/sleep` is a member; the harness and an unrelated sentinel are `foreign` in every sample |
| App-Sandbox control (outside a domain) | The ad-hoc signed `sb_child` with `com.apple.security.app-sandbox` runs and is sandboxed (`label-denied`) |
| appsandbox | `sb_child` exec inside the domain dies with SIGABRT before the first 100 ms sample |
| appsandbox-permissive | Same child under an `(allow default)` outer profile dies with SIGTRAP; the result does not depend on the deny-default rules |
| platformapp | Calculator is SIGKILLed by code signing: `Launch Constraint Violation` (crash report). This is a platform-app launch constraint, not a sandbox result |
| nested | `sandbox-exec` fails: `sandbox_apply: Operation not permitted`, exit 71 |
| selfinit | `sandbox_init` returns -1, errno EPERM; the process stays a member |
| spawnplain | Baseline `posix_spawn` of `/bin/sleep` succeeds; the child is a member |
| spawnmac | `posix_spawnattr_setmacpolicyinfo_np("Sandbox", …)` is accepted, `posix_spawn` returns EPERM; no child |
| setuid | Exec of setuid `/usr/bin/su` fails with EPERM; the actor stays a member |

No case left an unattributed new process or a process after rescue.

Harness faults found and fixed during this gate: a live process whose `proc_pidinfo`
failed was reported as `gone` (now `uncertain`); an unreaped zombie was `uncertain`
(now zombie through `sysctl`); unattributed new processes did not affect the verdict
(now they fail it).

Consequences:
- App-Sandbox binaries, nested `sandbox-exec`, self-sandboxing tools and setuid tools do
  not run inside a domain. This is a compatibility cost, not a membership hole.
- The Sandbox MAC spawn data format is private; the EPERM result applies to the one
  payload tried.

Next: fork-in-flight stop race, uncertain noise, delegation and adoption cases.

## Gate 2 follow-up

Gate 2 is now implemented and measured. See [Gate 2 decision](gate2-decision.md):
NO-GO for complete membership/empty confirmation, with separate positive observations
for known-member stop, adoption and isolation. The final scanner also has a retained
[Gate 1 regression PASS](20260926T115107Z/manifest.json). Neither result closes #141.
