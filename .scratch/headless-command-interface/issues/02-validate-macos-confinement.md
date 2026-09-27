# [Headless H02 · M0] Prove macOS process confinement and scoped CLI transport

<!-- rushdino-headless-adr0006:H02 -->

Status: blocked — M0 candidate NO-GO
Milestone: M0
Ticket kind: validation

## Source of truth

[Accepted ADR 0006](https://github.com/kienhaminh/rush_dino/blob/b20acd0/docs/adr/0006-headless-runtime-and-agent-command-interface.md) · [Specification](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/spec.md) · [Command contracts](https://github.com/kienhaminh/rush_dino/blob/b20acd0/.scratch/headless-command-interface/command-contracts.md).
Relevant sections: §§6–7, 9, 14. Public terminology is Plan; command tasks/process sessions are not Plan Runs.

## Parent

#90

## Blocked by

- #140 / S01: positive Seatbelt resource-boundary evidence.
- #141 / S02: positive native membership/control proof.
- #142 / S03: positive separate-owner failure/recovery evidence.
- #143 / S04: positive packaged qualification and performance review.

Issue closure with NO-GO does not satisfy these prerequisites.

Validation update (2026-09-26, PR #152): #140 has a
[bounded resource PASS](../../seatbelt-supervisor/validation/s01/decision.md), pending
review/merge. #141 completed its [capability investigation](../../seatbelt-supervisor/validation/s02/decision.md)
with NO-GO for the assessed candidates. Positive native lifetime proof is still absent;
#142/#143 and this gate remain blocked. Original lifetime counterexamples are unchanged.

## Outcome and scope

Prototype the actual supported macOS confinement backend, private supervisor/CLI channel and process ownership/termination path using real shell/toolchain children and grandchildren. Prove a useful edit/build/test workload can run with explicit roots, scratch, read-only toolchains and denied ambient authority.

## Acceptance criteria

- [ ] Children and grandchildren cannot read RushDino credentials/keychain or outside roots, escape symlinks, access operator HTTP/socket endpoints, or gain operator CLI mode by changing environment/binary path.
- [ ] Default network and unrelated local socket access is denied; explicit narrowly granted resources work without exposing operator credentials.
- [ ] Cancel, expiry, parent termination and supervisor failure leave no owned descendant able to mutate the fixture; PID reuse cannot establish ownership.
- [ ] A packaged helper/toolchain smoke run and evidence document backend/binding versions, signing constraints and viable limits; unsupported backends fail sandbox_unavailable with no unrestricted fallback.

## Verification coverage

A05, A08 from spec §15. Verify this ticket's part at its external seam; full milestone coverage is aggregated by the qualification ticket. For a validation/planning gate, these IDs identify requirements to prove or keep unavailable.

## Change surface

crates/server/src/system_broker.rs, crates/security, crates/cli/src/api_client.rs, macos helper packaging, scripts.

## Out of scope

Linux support, remote hosting, relying on cwd or shell-text classification as confinement.

## Merged-dev implementation baseline

Revalidated against `abaa491604c7e2341308c88e649a24f9e42d507f` (PR #89). The source links above preserve the accepted design snapshot; apply these current-code facts when implementing it:

- Migrations use UTC timestamp filenames after `20260925172557_baseline.sql`; pre-baseline databases are backed up and rebuilt by `db::open_and_migrate`, not converted in place.
- Plan persistence uses `works`, `work_*`, and `workflow_*`; the service/API modules are `plan_service.rs` and `plans_api.rs`.
- Existing Plan tool reads include `nodes`, `node_attempts`, and cursor-based `events`. Reuse them while enforcing task grants independently of the desktop operator's broader view.
- Project conversation binding, PM authority, Playbook constraints, general spans, Epoch snapshots, command runtime and JEV Choice execution remain prerequisites, not delivered by this merge.

## Implementation and evidence rules

- Read repository AGENTS.md and the linked contracts before editing. Use the user-selected feature worktree/branch and integrate current dev carefully; verify the Plan/ADR baseline and prerequisite changes have landed rather than copying stale branch code.
- Write the scenario and expected failures before production changes. Prefer E2E through production build_app, real migrations/listeners, fixture credentials and a temporary RUSHDINO_HOME. Do not mock authorization, filesystem effects or the process supervisor; recorded external-provider responses are allowed at HTTP boundaries.
- Keep each PR to this vertical slice. Name new migrations `<UTC YYYYMMDDHHMMSS>_description.sql` (the current `sqlx migrate add` format), one semantic change per file; never edit merged migrations. Extend the supported baseline schema and existing `works`/`work_*`/`workflow_*` Plan tables. Preserve concurrent edits; coordinate shared registration, startup and macOS model files with prerequisite owners.
- Retain evidence outside cleaned temporary homes: environment/commit/backend/model/catalog manifest, redacted events/receipts, relevant before/after digests and diff, check/cleanup output, SHA-256 checksums and one replay instruction.
- For production changes run cargo check --workspace, cargo clippy --workspace -- -D warnings, cargo test --workspace and format touched crates only. Run swift test and packaged smoke when desktop/helper packaging changes. Validation/planning-only tickets report their applicable checks and limits instead of claiming an implementation gate.

## Validation result — PR #122

**Blocked: M0 candidate NO-GO.** [Decision and exact replay](https://github.com/kienhaminh/rush_dino/blob/db2335e9fd1db439e9fde785cdf894acf244e062/.scratch/headless-command-interface/validation/h02/decision.md) · [Manifest](https://github.com/kienhaminh/rush_dino/blob/db2335e9fd1db439e9fde785cdf894acf244e062/.scratch/headless-command-interface/validation/h02/evidence/20260926T054030Z/manifest.json).

The confined C edit/build/check, outside-file/symlink/credential denials, inherited private channel, narrow loopback grant, observed graceful/expiry cleanup and ad hoc package smoke passed their fixtures. Two hard lifetime requirements failed:

1. A `setsid()` grandchild survived cancellation of the original process group and continued writing (marker 4 → 10 bytes).
2. After SIGKILL of its supervisor, both root and detached descendant remained live; the marker grew 3 → 10 bytes.

The outer harness subsequently stopped its known fixture processes and confirmed mutation ceased, deleted the synthetic keychain and removed temporary homes. No real RushDino home or credential was used. This rejects the tested candidate based on measured behavior, not solely API deprecation. Developer ID/notarized distribution and general PID-reuse-safe ownership remain unproven.

Before this issue can close, validate a backend/lifetime boundary that owns every descendant despite reparenting, session changes and control-process failure. Keep dependent execution unavailable with `sandbox_unavailable`; do not weaken the accepted cleanup contract or add an unrestricted fallback.

## Lifetime follow-up

The [lifetime addendum](../process-lifetime-spec.md) is authorized for bounded
validation. A [new launchd/group-filter probe](../validation/lifetime/decision.md)
also produced NO-GO: all five owner-death fixtures kept mutating, including a
same-group child ignoring SIGTERM. `posix_spawn` group/session attributes escaped
the direct syscall denials. The harness verified cleanup separately. No replacement
production backend is selected and all downstream gates remain unchanged.

<!-- rushdino-seatbelt-supervisor:addendum -->

## Selected native design and validation split — 2026-09-26

Source of truth: #139 contains the full Seatbelt/separate-Supervisor spec, research and L01–L14. Architecture selection does not qualify a lifetime primitive. Existing group/launchd measurements remain NO-GO; a separate helper alone is not enforcement.

This gate now requires positive, reviewed evidence from #140, #141, #142 and #143. Their closure alone is insufficient. #141 must stop with an explicit blocker if no in-scope native primitive can establish membership before effects and identity-safe control. #142 must fault the server, Supervisor and actual lifetime owner separately and together. #143 must qualify the actual distribution mode and record performance.

The retained local lifetime follow-up also produced five NO-GO cases: same-group noncooperative children survived root death, and spawn attributes bypassed direct session/group denials. These are additional failures, not a production pass. See the research embedded in #139. No VM, privileged installation or relaxed lifetime contract is authorized.

- [ ] Positive #140–#143 artifacts cover all L01–L14 properties at the M0 seam, identify the actual native primitive and supported host/signing matrix, and distinguish outer rescue from candidate cleanup.
- [ ] Record supported policy/API/protocol versions and measured timing bounds; unsupported combinations remain sandbox_unavailable.
- [ ] Preserve all failed evidence and leave M1 blocked on NO-GO/HARNESS_LIMITED. Production verification remains #107.
