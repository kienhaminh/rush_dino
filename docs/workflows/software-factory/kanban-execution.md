# Tasks/Kanban factory execution

Date: 2026-10-14. Status: implementation handed off for external verification and final review (`work_1691d9af-f488-1f41-63e4-d6b0a080bf6f`).

The user authorized real task creation, assignment to existing Agents, execution and results tracking. They selected a stacked draft PR against `feat/workflow-orchestration`, dependent on PR #300 (verified open, base `dev`). Retarget only after that foundation merges; do not merge or deploy automatically.

## Intake evidence

- First run `work_8523ba36-1ed9-ac3a-f317-f86caf208751` exhausted the legacy single-call node reservation during a tool-using session. Reconciled after checking its trace; no implementation occurred.
- Fresh run `work_e37c6fba-6270-d6f9-8395-b3782cb8fcab` persisted successful Rex triage, Stego investigation and Bronto scope outputs. Its first verifier attempt exceeded the former 24 KB request limit. The second verifier evaluated the criteria but failed exact-source-quote validation. The run remains failed; these results must not be described as a completed intake.
- Delivery scope comes from the user's explicit confirmation and the reviewed proposal. Task = one `agent_session` Workflow; reuse canonical Project admission, provider binding, durable state and commands. No parallel task runtime or fake completion state.

## Prerequisite repairs

- Reserve cumulative session usage separately from a one-shot agent node. The existing Workflow E2E now reports three 20,000-token session calls and passes beyond the former 32,768-token cap.
- Allow optional bounded `bash.timeoutSeconds` (1–3600; default 30) for foreground build/test operations. Broker tests cover default, explicit timeout and invalid input before launch.
- Allow admitted 64 KiB input plus prompt framing in one-shot verification. The Workflow E2E reproduces the prior context refusal with aggregate outputs over 24 KB, then passes with the fix (8.62 seconds).
- Clarify the verifier's exact-substring quoting instruction. Validation remains strict; a model's `passed: true` cannot override malformed evidence.

Focused evidence is local to this machine under `/private/tmp/rushdino-*-{before,after}.log`. Runtime benchmark snapshots are under `/private/tmp/rushdino-kanban-benchmark-{before,after}/`. These are short, loaded samples: memory is similar; latency differences are noisy and are not a reliable performance claim.

The live agent loop was configured to allow 80 iterations for this authorized factory execution. No credential contents were copied to logs. Main owns integration with the existing dirty checkout and the final local rebuild/restart and provider-backed task smoke.

## Delivery handoff

The delivery created `.worktrees/sf-tasks-kanban-40aadba2` on `feat/sf-tasks-kanban-40aadba2`, based on `101c66bd553a1d62a0726a791ff566f3ff5d3196`. Ankylo implemented the API, canonical Project binding, filters, Tasks UI and E2E harness across two sessions. Both sessions exhausted their cumulative reservation; their unknown outcomes were inspected and reconciled, preserving edits. They are not successful implementation receipts.

Main completed the integration and corrected issues found in execution: incomplete Agent/workspace admission, legacy one-shot Agent compatibility, lazy result fetching, selecting the assigned Agent's current-revision output, deterministic attempt ordering, and mobile dialog scrolling. The original checkout's pre-existing changes were preserved through three-way file merges.

The factory's nested macOS sandbox could not run the full CLI/browser suites. Main ran the same candidate with the authorized external runner; containment was not weakened. The first full run exposed two compatibility expectations, which were corrected before the final run. Targeted HTTP coverage verifies authorization, validation, idempotency, immutable revisions, stale commands and execution. Browser coverage verifies create/edit/reassignment/reload, successful and failed runs, filtering, result loading and mobile wheel/keyboard scrolling with a reachable footer.

After rebuilding and restarting both local services, a task was created through the live Tasks UI and assigned to Stego: `work_2711bec480a030ede07baf6ca9ffe902`. It read `CODING_STANDARDS.md`, persisted the requested summary using the real configured provider and completed with `criteria_verified`. Final review and PR publication must use the verified candidate SHA and retain these execution limitations in the PR evidence. A bounded review/PR revision was started against the committed candidate. Its read-only Triceratops session lost the provider stream and produced no review receipt; the operator confirmed its tools had ended and reconciled it. Publication was held. Independent review and final workspace verification are owned by Main before any PR can be published. The test-only admission assertion now counts Project request rows through their canonical run binding, excluding concurrent result synthesis.
