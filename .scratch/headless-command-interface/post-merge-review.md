# Headless planning audit after PR #89

Reviewed baseline: `abaa491604c7e2341308c88e649a24f9e42d507f` on `dev` and
`origin/dev`. Comparison: `b20acd0255fdb948acd0372208de4b4db41dfdb9...abaa491`.
Scope: accepted ADR 0006, headless spec/contracts, epic #90 and tickets #91–#120,
plus their Phase 1 prerequisites #78–#88. This is a planning audit, not a claim that
the planned runtime has been implemented or security-tested.

## Standards

The material mismatch was persistence guidance. Numeric migrations such as `034`
would sort before the new timestamp baseline and could attempt to alter missing
tables. Updated the spec and all 30 tickets to UTC timestamp filenames and the
current `works`, `work_*`, `workflow_*` schema. Current service modules are
`plan_service.rs` and `plans_api.rs`.

Evidence: `AGENTS.md` SQL convention; `crates/common/src/db.rs` `open_and_migrate`;
`crates/common/migrations/20260925172557_baseline.sql`. Pre-baseline databases are
backed up and rebuilt; new headless migrations preserve supported-baseline history
through additive changes, not an invented legacy conversion path.

## Spec

- Preserve existing Plan reads in H25/#115: `nodes`, `node_attempts`, `events`.
  The appendix maps the legacy spelling to canonical `plan.node-attempts` and
  preserves revision IDs, attempt ordering, exclusive event cursors and bounded
  outputs. Evidence: `crates/agent/src/tools/plan.rs` and
  `crates/server/src/orchestration/plan_store/graph/queries.rs`.
- Separate task grants from the existing desktop operator-wide Plan view. The
  existing service validates ownership and applies a conversation gate to other
  sources; copying the desktop-source branch into task admission would widen task
  access. H21/#111 and H25/#115 now make the distinction explicit. Evidence:
  `crates/server/src/orchestration/plan_service.rs` `graph_tool`.
- H04/#94 and H05/#95 are still needed: project/Plan associations are not project
  conversation bindings, and Plan receipts are not command-task admission receipts.
  Current conversation identity uses owner/source/kind; there is a `desktop` seed,
  no required `main` seed or retired external-thread identity.
- H05/#95 now depends on #85 and explicitly attributes direct project Activity to
  global/project caps. Phase 1 #85 only covers Plan-backed project attribution;
  without the follow-up, a coding task without a Plan could evade the project cap.
  Later JEV calls inherit that same trusted project identity and accounting chain.
- The spec handoff now points to the published tracker. #78's ADR 0006 status is
  corrected from proposed to accepted; its implementation remains in #90.

## Still valid

All 30 headless tickets remain justified. Existing immutable Plan revisions,
receipts, lifecycle and budget code should be reused; PM authority, project
conversations, Playbook constraints, independent semantic verification, general
spans, Epoch snapshots and the headless command runtime are not supplied by this
merge. Keep M0 → coding → JEV → Plan/Playbook; optional background work can run
alongside M3 after M2. M4 is still a planning gate for the next reserved scope.

No issue was closed, split or created by this audit. Readiness labels are preserved:
headless #91/#92 are unblocked; Phase 1 labels indicate specification readiness and
must still be combined with each issue's Blocked by prerequisites before execution.

## Verification

- Two independent read-only review axes: standards/schema guidance and functional
  spec/dependency compatibility. No additional actionable finding remained after
  the corrections above.
- PR #89 reports successful `rust` and `desktop-macos` CI checks:
  https://github.com/kienhaminh/rush_dino/actions/runs/36218149163
- Local document links, whitespace, all A01–A29 mappings and tracker dependency
  graph are checked; remote issue bodies are read back after publication.
- No runtime source or schema was changed by this audit. No new Rust/Swift test run
  was needed for these documentation edits; the cited CI is the merged PR's run.
