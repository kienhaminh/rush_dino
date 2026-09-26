# [Headless S04 · M0] Qualify packaged Supervisor and measure local overhead

<!-- rushdino-seatbelt-supervisor:S04 -->

GitHub: [#143](https://github.com/kienhaminh/rush_dino/issues/143). Specification: [#139](https://github.com/kienhaminh/rush_dino/issues/139).

Status: blocked.
Kind: qualification. Parent gate: #92; headless epic: #90.
Source: [Supervisor spec](../spec.md), §§9–11; lifetime L14 plus S01–S03 evidence.

## Blocked by

- #142 / S03 — positive resource, ownership and separate-owner failure evidence from S01–S03.

## Outcome and scope

Package the validated helper in a disposable bundle using RushDino's real distribution
approach. Establish exact supported host/signing combinations and useful coding
performance before #92 selects the backend. Do not introduce background service mode.

## Acceptance criteria

- [ ] Verify macOS 26 arm64 on recorded exact builds in developer/ad-hoc and actual
  Developer ID/notarized modes. Record helper/protocol/policy identities and reject
  replaced/missing/mismatched helpers before workload effects; PATH is not trusted.
- [ ] Replay relevant S01–S03 confinement, owner-death and useful offline coding cases
  with packaged artifacts. Reuse evidence/harnesses; signing success alone is insufficient.
- [ ] Unsupported host/signature/entitlement combinations remain unavailable. Missing
  distribution credentials/infrastructure is HARNESS_LIMITED and leaves that mode unqualified.
- [ ] Compare direct, Seatbelt-only and Seatbelt+Supervisor on identical fixture/toolchain
  inputs; include >=30 warm launches, >=5 fresh-helper launches, 1/2 concurrent tasks,
  p50/p95, RSS/CPU, output throughput, build/test wall time and cleanup latency.
- [ ] Evaluate spec review budgets: <=100ms p95 added warm-launch latency, <=30MiB idle
  RSS per task Supervisor and <=10% median overhead on a >=10s offline build. Record
  any miss as requiring an explicit tuning/target decision, never relaxed confinement.
- [ ] Retain package/source hashes, host and signing matrix, timings, checksums, effect
  and cleanup evidence, exact replay instructions, unsupported cases and release recommendation.
- [ ] Submit an L01–L14 coverage matrix to #92, clearly distinguishing M0 qualification
  from later #107 production E2E. #92 can pass only with positive complete evidence.

## Verification and change surface

Use `scripts/build-and-run.sh`, `scripts/sign-and-notarize.sh`,
`scripts/xcode-bundle-server.sh` as packaging references; keep disposable validation
scripts/artifacts separate from enabling production paths. Store results under
`.scratch/seatbelt-supervisor/validation/s04/`. Use synthetic credentials and temporary
runtime homes. No live install, production launch or M5 service registration is required.

## Completion and exclusions

The final backend decision must name the validated native primitive, supported APIs,
host matrix, immutable policy and timing bounds. A NO-GO is retained; it does not open
M1. Production packaging lands with #98 and is qualified again by #107. Excludes VM,
Intel claims without evidence, root installs, new entitlements and Phase 1 implementation.
