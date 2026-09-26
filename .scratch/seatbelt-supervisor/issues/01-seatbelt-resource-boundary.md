# [Headless S01 · M0] Qualify Seatbelt policy and inherited authority

<!-- rushdino-seatbelt-supervisor:S01 -->

GitHub: [#140](https://github.com/kienhaminh/rush_dino/issues/140). Specification: [#139](https://github.com/kienhaminh/rush_dino/issues/139).

Status: bounded resource validation passed; awaiting PR #152 review/merge.
Kind: validation. Parent gate: #92; headless epic: #90.
Source: [Supervisor spec](../spec.md), §§3–5, 9–10; [research R1/R6](../research.md).

## Blocked by

None. This can run independently of S02. A pass alone does not open #92.

## Outcome and scope

Extend the existing disposable confinement harness with the selected deny-by-default
Seatbelt launch contract. Exercise a real offline edit/build/check workload through a
private task channel, with the inherited environment/descriptors and resource profile
that the separate Supervisor will use. This is a validation slice, not a new production
command path or a replacement for #98.

## Acceptance criteria

- [x] Inventory failure scenarios before changes; preserve original H02 NO-GO evidence.
- [x] Exact argv, isolated HOME/cache/temp and read-only toolchain work for a real
  child/grandchild fixture; record profile, effective grants and digests.
- [x] Outside-root/symlink/rename/writable-ancestor attempts and synthetic credential,
  keychain, operator HTTP/Unix-socket and ambient launcher attempts cannot escape.
- [x] Select a project root that contains synthetic runtime credentials plus the
  Supervisor journal/control paths. Those protected resources remain inaccessible
  despite the broader grant, including renamed/symlinked ancestor variants; denial
  is verified from children as well as the root workload.
- [x] Inject pre-opened outside-file/directory/operator-socket descriptors and secret
  environment variables into the trusted launcher; none reaches the workload except
  the declared scoped descriptor allowlist. Workload cannot access helper control/journal.
- [x] Task-mode CLI environment/path edits cannot switch to operator authority; workload
  host calls and Supervisor administration use separate authenticated channels.
- [x] Default network is denied; one supported narrow grant works; unrelated endpoints
  remain denied. Unsupported domain/proxy grants are rejected without a broader fallback.
- [x] Invalid profile, missing helper/backend or incompatible handshake produces
  `sandbox_unavailable` with no workload marker. Do not claim lifetime success here.
- [x] Save replayable evidence with hashes, host/backend/policy versions, denial and
  useful-work results, and separate outer-harness cleanup.

## Verification and change surface

2026-09-26 result: [S01 decision](../validation/s01/decision.md), with eight passing
resource groups and retained exact replay/checksums. The fixture uses separate scoped
channels; it does not claim production CLI/Supervisor authentication or lifetime proof.
#142 still requires positive #141, which remains NO-GO. Keep this ticket open pending
PR #152 review/merge; positive resource evidence alone does not open #92.

Real process fixtures in `scripts/headless-confinement/` and retained evidence under
`.scratch/seatbelt-supervisor/validation/s01/`; reuse current helper/fixture code where
appropriate. Cover L11/L13/L14's resource portion and H02 confinement regression.
Use temporary `RUSHDINO_HOME` and synthetic credentials. No operator runtime access.

## Completion and exclusions

Publish PASS/NO-GO/HARNESS_LIMITED for each case. S03 requires a positive resource result,
not just issue closure. Excludes native ownership design, production server wiring,
new scopes, background service, VMs and privileged installation. Preserve the user's
single worktree/branch constraint; coordinate shared harness edits with S02.
