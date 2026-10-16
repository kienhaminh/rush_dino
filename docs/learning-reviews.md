# Learning across Main and Projects

**Learning** reviews Main and local Project PM work, including retained Project chat history. Each Project also keeps its own Learning history. Operator-triggered analysis uses the configured model and saved execution evidence, without tools or authority to change the workspace.

The loop is completed work → evidence-backed finding → reviewed lesson → fresh Epoch → subsequent Main/team work. Approval changes shared guidance, not skill files, knowledge-graph records, tool implementations or permissions. Lessons can be revoked.

## Evidence and scope

A review selects at most 20 completed or failed assistant chat runs from the last 30 days. Each requires a matching root trace, recorded Epoch and local-owner origin: desktop, private Telegram or background session. Project PM runs also require a persisted Project request whose Agent, Project and origin (Main or that Project's background session) match the root trace. System reviews include Main and Projects; Project reviews filter by persisted PM attribution or a retained Project conversation's immutable binding.

Background UI actions (machine/disk reviews, automation investigations, Project actions) carry `background: true` in analyzer input and saved evidence. The analyzer judges execution, treating their machine-made templates as neither operator preferences nor recurrence. Group conversations, Trials, standalone delegated/Workflow runs, active work and unattributed runs are excluded. Descendant tools can supply evidence but never count as independent episodes.

The corpus is capped at 48,000 serialized bytes, reduced for the configured/catalog context window (32,768 fallback for unknown models), with output and instruction space reserved. The collector trims trailing sources per episode, then oldest episodes until the request fits. Only transmitted sources validate citations; omitted runs count as skipped coverage. This byte budget is not an exact tokenizer count.

Each episode supplies input/output excerpts (2,400 bytes each), partial historical Epoch context (1,800 bytes) and at most 12 descendant tool spans. Tool input/output/outcome sources retain run, trace, span, Agent and Project attribution. Recorded tool calls expose skill reads and knowledge retrieval, not complete store snapshots. Collection bounds spans that may already be truncated or missing at capture. Sample absence does not prove an instruction, skill or tool was absent from execution.

Credentials are redacted before inference and storage. Evidence retains the redacted source snapshot, SHA-256 hash and exact verified quote. The quote proves provenance, not the model's causal interpretation. Saved evidence survives runtime-row and detailed-trace expiry; opening a trace still requires its availability. Recurrence requires two distinct root runs in the current sample; repeated citations from one run count once.

Categories distinguish missing guidance, non-compliance, harmful guidance, failed skill triggers and runtime defects. Targets are Main instructions, skill use, knowledge, tool use, runtime or general observations. Findings and target names remain model judgments. Project evidence can inform reusable system procedures; keep Project-specific facts out of approved shared instructions.

## Reviewed lessons

Only recurring **system** findings targeting Main instructions, skills, knowledge or tool use can become shared lessons. Review the evidence, edit the exact instruction and approve it. Runtime/general findings are ineligible. Limits are 12 active lessons, 6,000 total instruction characters and 1,600 per instruction. Duplicate active approvals of a finding are rejected.

Lessons can require completion evidence, clarify skill triggers, require retrieving/citing a Project source, or specify tool argument validation and error recovery. They guide behavior; broken tools need code fixes and incorrect knowledge needs explicit content edits.

Approved guidance is frozen into the Epoch. Main receives all active lessons; captured Agent prompts and unnamed Workflow agents receive skill/knowledge/tool lessons. Main-specific lessons stay with Main. Conversations refresh their Epoch for the next turn after successful compaction or a context reset; running work and bound Workflow runs retain their snapshot. Approval/revocation takes effect at that boundary, not retroactively. Epochs referenced by saved evidence or approved/revoked lesson records remain inspectable.

Approval is manual; there is no periodic scheduler, automatic skill rewrite or automatic Experiment. [Trials](adr/0007-operator-side-by-side-trials.md) can evaluate candidate behavior separately. E2E checks prove guidance reaches the runtime, not that a proposed lesson improves real-world quality.

## API and operational behavior

- `GET /api/learning-reviews` and `POST /api/learning-reviews` with `{}` list/create system reviews.
- `GET /api/projects/:id/learning-reviews` and `POST` with `{}` list/create Project reviews.
- `GET /api/learning-lessons` returns `{ "items": [...] }`, active first and then recent history (up to 100).
- `POST /api/learning-lessons` with `{ "reviewId", "findingId", "instruction" }` approves the exact shared instruction.
- `DELETE /api/learning-lessons/:id` revokes a lesson and returns its retained record.

Review DTOs have `scope: "system" | "project"`, with nullable `projectId`. Findings include `target` and optional `targetName`; evidence includes `sourceKind` (`run`, `tool_input`, `tool_output`, `tool_outcome`) and optional `spanId`, `agentId`, `projectId`.

Analysis is traced under the `learning_review` purpose, stops on the kill switch, and times out after 60 seconds. System calls are traced without a Project; Project calls carry that Project. Concurrent analysis of the same scope returns conflict; do not auto-retry. Provider/schema failures save no clean report. An unchanged corpus, rubric and provider configuration reuse a saved review; tool-source changes invalidate the cache.

Issues group by category, target, target name and normalized title; paraphrases can form separate Issues. Counts describe each report's sample. Coverage excludes active runs and can lag trace persistence. Zero analyzed episodes means insufficient coverage, not a quality verdict.

See the [verification artifacts](research/backpass-learning/README.md) for repeatable API and native checks.

## Epoch retention

Settings → Epoch retention controls `prompt.epoch_retention_days`: Forever (0), 30, 90, 180 or 365 days, or a custom whole number from 1 to 36,500. Forever is the default, including configs missing this field. Save persists the choice without immediate deletion. Startup and 24-hour sweeps read the saved setting; the next sweep uses changes without a restart.

Expired snapshots are removed only when unprotected by current conversation/Workflow run bindings, command tasks, Experiment variants, retained trace spans (including pinned traces) or saved Learning evidence. Protection can retain an Epoch indefinitely; retention is not a storage cap. Expired unprotected conversation history is pruned first; recent history protects its snapshot. Reusing an identical snapshot refreshes last use, protecting it between capture and binding.

`GET /api/epochs/retention` previews eligible snapshot/history counts; `POST /api/epochs/retention` with `{}` cleans up using the saved setting. Both return `retentionDays`, `epochsEligible`, `historyEntriesEligible`, `epochsDeleted` and `historyEntriesDeleted`; preview deletion counts are zero. Zero retention disables history and snapshot cleanup. Selection/deletion share one SQLite transaction. Deleted prompt content loses its detailed diff; trace rollups keep Epoch IDs. SQLite reuses freed pages, so its file need not shrink immediately.

The signed HTTP E2E in `crates/server/tests/it/epoch_retention.rs` emits `target/tmp/epoch_retention.json`; native smoke verifies custom 45-day and Forever values through the Settings API.

### Manual cleanup and current status

Epoch retention Settings offers **Refresh** and **Clean up now**. Save retention changes before cleaning; manual and automatic cleanup use the same saved period and protections. Forever, stale/failed statistics, an operation in progress or no eligible history/snapshots disables cleanup.

The API's `status` gives total/protected/eligible Epoch counts, total/eligible conversation-history counts, snapshot/eligible payload bytes and check time. POST status is **after** deletion; top-level eligibility counts describe candidates **before** deletion. Payload bytes measure stored prompt layers, Agent snapshots and tool digest as UTF-8, not SQLite file size or immediately reclaimable disk space. **Refresh** obtains a new point-in-time view.

`lastCleanup` retains the latest successful enabled sweep's time, configured days, deleted Epoch/history counts and payload bytes. Manual/automatic sweeps share this record and commit it atomically with deletion. GET, disabled cleanup and failed transactions leave it intact; successful enabled sweeps with no candidates record zero deletions.
