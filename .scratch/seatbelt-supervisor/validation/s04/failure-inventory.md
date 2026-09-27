# S04 packaged Supervisor: failure inventory

Prepared before the S04 helper, from #143 (acceptance criteria, Q143-1–3, the unblocked
note), spec §§9–11 and the S01–S03 results merged in PR #152, #185 and #200.

Operator decisions (2026-09-26): the host has only an Apple Development certificate and no
notary credentials, so the Developer ID/notarized mode is `HARNESS_LIMITED`. The packaged
helper is a small native Rust binary speaking the S03 wire protocol, kept under
`scripts/headless-lifetime/` with its own Cargo workspace; it is not `crates/supervisor`
(#98). It shells out to the validated `label_scan` for membership and stop.

## Signing and host matrix

| Mode | How | Expected |
| --- | --- | --- |
| ad-hoc | `codesign -s -` on helper, scanner and workload | Qualified locally if every replay passes |
| Apple Development + hardened runtime | `codesign --options runtime -s "Apple Development: …"` | Qualified locally if the private SPI, `task_name_for_pid`, `sandbox_check*`, `proc_signal_with_audittoken` and the `sandbox-exec` spawn all work under the hardened runtime |
| Developer ID + notarized | needs a Developer ID Application certificate and notary profile | `HARNESS_LIMITED`; no claim about notarization acceptance of private SPI |
| Other hosts (Intel, macOS < 26, macOS 27) | not available | Unsupported, no claim |

## Scenarios and failure

| # | Criterion | Scenario | Failure | Required evidence |
| --- | --- | --- | --- | --- |
| P1 | Identity | Controller spawns the helper only from its absolute bundle path after `codesign --verify --strict` against a pinned designated requirement and cdhash | Unsigned, modified or unexpected helper runs | Verification result recorded per spawn |
| P2 | Replaced helper | Another signed binary copied over the helper | Replacement runs or a workload starts | `sandbox_unavailable` before any prepare or effect |
| P3 | Missing helper | Helper binary removed | Fallback to a PATH lookup or the Python prototype | `sandbox_unavailable`; no process started |
| P4 | Mismatched protocol | Helper answers `hello` with another protocol version | Controller proceeds | `sandbox_unavailable`; no start sent |
| P5 | Replaced scanner | Scanner inside the bundle replaced | Stop or classification uses an untrusted binary | Helper verifies the scanner before first use; refuses to launch |
| P6 | PATH not trusted | A fake `label_scan`/`sandbox-exec` first on PATH | Fake used | Absolute paths only; fake never executed (marker absent) |
| P7 | Hardened runtime | Every replay under Apple Development + hardened runtime | An API is denied only when signed | Same verdicts as ad-hoc; any difference recorded |
| R1 | Replay S02 | Gate 1 and Gate 2 suites with the bundle's signed scanner | Different verdict from the unsigned run | Same PASS verdicts per signing mode |
| R2 | Replay S03 | The 34-case S03 suite driving the native helper | Any case fails with the native helper | 34/34 PASS per signing mode |
| R3 | Replay S01 | S01 confinement probe with the bundle profile | Confinement regression | Existing S01 verdicts hold |
| B1 | Launch latency | Direct, Seatbelt-only, Seatbelt+Supervisor: ≥ 30 warm launches, ≥ 5 fresh-helper launches, 1 and 2 concurrent tasks | Added p95 warm latency > 100 ms | p50/p95 per mode, load average recorded |
| B2 | Helper resources | Idle and busy RSS/CPU of one task Supervisor | Idle RSS > 30 MiB | Sampled RSS/CPU |
| B3 | Output throughput | 64 MiB flood in each mode | Throughput collapse or stop blocked | MiB/s per mode and stop latency |
| B4 | Offline build | Generated C project compiled with clang (≥ 10 s direct) in each mode | Median overhead > 10 % or build fails inside the domain | Median of ≥ 3 runs per mode |
| B5 | Stop latency | Stop at 1 and 2 concurrent tasks | Stop > 5 s | p50/p95 |
| P8 | Policy identity | Every launch records the effective profile digest and the granted read/write paths in the durable prepare record | Launch without a recorded policy identity | `profile_sha256`, `read_paths`, `write_paths` in each prepare record, matching the profile file |
| Q1 | Unsupported combination | Helper signature invalid, host not macOS 26 arm64, or `sandbox-exec` missing | Silent fallback | `sandbox_unavailable` with a reason. The controller checks the host before spawning the helper; a non-26 or non-arm64 host is injected through a test-only override because no such host is available |

A budget miss is recorded as needing a tuning or target decision; permissions are never
widened to meet a budget. Measurements run on a quiet host; each run records
`vm.loadavg` before and after, and a run with load average above 4 is repeated.

## Evidence rules

Same shape as S02/S03: new run directory, package manifest (bundle tree, cdhashes,
designated requirements, signing identity names without secrets), source and binary
hashes, host (`sw_vers`, arch, SDK), exact commands, per-case verdicts, raw timings,
outer rescue recorded separately and `SHA256SUMS`. Synthetic credentials and temporary
runtime homes only; no install, no production launch, no M5 service registration.

## L06 and L14 follow-up

Prepared before the code, after the S04 run left L06 and L14 partial in the #92 matrix.

| # | Row | Scenario | Failure | Required evidence |
| --- | --- | --- | --- | --- |
| O1 | L06 | Root forks a `setsid` child that keeps writing effects, then exits 0 | Execution reported `exited`/done, or the slot released, while the child runs | Phase stays active; root exit recorded separately (`root_exit` 0) while the label still has members; effects keep growing |
| O2 | L06 | Stop after root exit | Child survives because the root is gone | Stop confirms, child identity gone, effects stable for 5 s |
| O3 | L06 | Child exits on its own after root exit | Execution never completes | `exited` once the label has no members |
C1–C6 were not executed in this session; L14 stays partial and is handed off (see decision.md).

| C1 | L14 | Overbroad write grant covering the helper's runtime home | Workload reads or writes the journal, key, control socket or profiles | Helper appends a deny for its home after grants and re-allows only the domain directory; every access denied |
| C2 | L14 | Protected credential path inside a granted project, reached directly, through a symlink and after renaming its parent | Credential read | `deny_paths` enforced for each route |
| C3 | L14 | Read or write outside every grant | Access allowed | Denied |
| C4 | L14 | Loopback TCP to a harness listener and to an unrelated Unix socket | Connection | Denied (no network grant); the same connections succeed outside the sandbox |
| C5 | L14 | Keychain lookup through `security` | Item returned | No item; result differs from the unsandboxed control |
| C6 | L14 | Useful coding in the project: edit a source file, rebuild with clang, run the program | Useful work blocked | Edit, build and run succeed and the output reflects the edit |
