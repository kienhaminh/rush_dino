# Learning across Main and Projects

The **Learning** page reviews Main and local Project PM work together, including retained Project chat history. A Project page also keeps its own Learning history. Analysis is operator-triggered and uses the configured model. It reads saved execution evidence without tools or authority to change the workspace.

The improvement loop is: completed work → evidence-backed finding → operator-reviewed lesson → fresh Epoch → subsequent Main/team work. Lessons can be revoked. Approval changes shared guidance; it does not rewrite skill files, knowledge-graph records, tool implementations or permissions.

## Evidence and scope

A review selects at most 20 completed or failed assistant chat runs from the last 30 days. Each needs a matching root trace, recorded Epoch and a local-owner origin that is the desktop, a private Telegram chat or a background session. Project PM runs additionally need a persisted Project request whose agent, Project and origin (Main, or a background session of that Project) match the root trace. System reviews include Main and Projects; Project reviews filter by the persisted PM run attribution or the immutable binding of a retained Project conversation. A background session is the conversation of a UI action (a machine or disk review, an automation investigation, a Project action). Its episode carries `background: true`, in the analyzer's input and on its saved evidence, because its input is a machine-made template rather than the operator's words; the analyzer is told to judge how the work was done and not to treat the template as an operator preference or as recurrence. Group conversations, Trials, standalone delegated/Plan runs, active work and unattributed runs are excluded. Descendant tools of an eligible root can contribute evidence; they never count as independent episodes.

The serialized corpus is capped at 48,000 bytes, reduced further using the configured/catalog model context (32,768 fallback for unknown models), reserving output and instruction space. The collector trims trailing sources per episode, then removes oldest episodes until the request fits. Only transmitted sources can validate a citation; skipped coverage includes omitted runs. This conservative byte budget is not an exact tokenizer count.

Each episode supplies input/output excerpts (2,400 bytes each), partial historical Epoch context (1,800 bytes), and at most 12 descendant tool spans. Tool input/output/outcome sources retain their run, trace, span, agent and Project attribution. Skill reads and knowledge retrieval are visible when recorded as tool calls; this is not a complete snapshot of a skill or knowledge store. Spans are bounded at collection and may already be truncated or missing at trace capture. Absence from this sample is not evidence that an instruction, skill or tool was absent from execution.

Credentials are redacted before inference and storage. Evidence includes the redacted source snapshot, SHA-256 hash and an exact verified quote. A matching quote establishes provenance, not the model's causal interpretation. Saved evidence survives expiry of runtime rows and detailed traces; opening a trace still depends on its availability. Recurrence requires two distinct root runs in the current sample. Repeated citations from one run count once.

Categories distinguish missing guidance, non-compliance, harmful guidance, failed skill triggers and runtime defects. Targets identify Main instructions, skill use, knowledge, tool use, runtime or general observations. Findings and target names remain model judgments. System analysis can use Project evidence to suggest reusable procedures, but approval must keep Project-specific facts out of shared instructions.

## Reviewed lessons

Only recurring findings from a **system** review, targeted at Main instructions, skills, knowledge or tool usage, can become shared lessons. The operator sees the evidence, edits the exact instruction and approves it. Runtime/general findings cannot be activated as lessons. There are at most 12 active lessons and 6,000 instruction characters in total; each instruction is limited to 1,600 characters. Duplicate active approvals of the same finding are rejected.

Examples: a Main lesson can require checking completion evidence before reporting success; a skill lesson can clarify when to load a named skill; a knowledge lesson can require retrieving and citing the relevant Project source; a tool lesson can specify argument validation and error recovery. These affect agent behavior through guidance. A broken tool implementation still needs a code fix, and an incorrect knowledge record still needs an explicit content edit.

Approved guidance is frozen into the Epoch. Main receives all active lessons. Captured employee-agent prompts and unnamed Plan agents receive shared skill/knowledge/tool lessons, while Main-specific lessons stay with Main. New conversation turns refresh their Epoch when guidance changes; running work and already-bound Plan runs retain their snapshot. Approval/revocation is therefore effective at the next applicable boundary, not retroactively. Epochs referenced by saved Learning evidence and approved/revoked lesson records remain inspectable.

No autonomous approval, periodic scheduler, automatic skill rewrite or automatic Experiment is part of this implementation. The existing Trials workflow can separately evaluate candidate behavior. The E2E checks prove that approved guidance reaches the runtime; they do not establish that an LLM's proposed lesson improves real-world quality.

## API and operational behavior

- `GET /api/learning-reviews` and `POST /api/learning-reviews` with `{}` list/create system reviews.
- `GET /api/projects/:id/learning-reviews` and `POST` with `{}` list/create Project reviews.
- `GET /api/learning-lessons` returns `{ "items": [...] }`, active first and then recent history (up to 100).
- `POST /api/learning-lessons` with `{ "reviewId", "findingId", "instruction" }` approves the exact shared instruction.
- `DELETE /api/learning-lessons/:id` revokes a lesson and returns its retained record.

Review DTOs have `scope: "system" | "project"`, with nullable `projectId`. Findings include `target` and optional `targetName`; evidence includes `sourceKind` (`run`, `tool_input`, `tool_output`, `tool_outcome`) and optional `spanId`, `agentId`, `projectId`.

Analysis is metered under `learning_review`, honors global/Project caps and the kill switch, and has a 60-second provider timeout. System review cost is global; Project review cost belongs to that Project. In-flight analysis for the same scope returns conflict; do not auto-retry it. Provider/schema failures do not save a misleading clean report. An unchanged corpus, rubric and provider configuration reuse a saved review. Tool-source changes invalidate this cache.

Issue grouping uses category, target, target name and normalized title; paraphrased titles can form separate Issues. Counts shown on a report describe its own sample. Coverage excludes active runs and can lag trace persistence. Zero analyzed episodes means insufficient coverage, not a quality verdict.

See the [verification artifacts](research/backpass-learning/README.md) for repeatable API and native checks.

## Epoch retention

Settings → Epoch retention controls `prompt.epoch_retention_days`. Choose Forever (0), 30, 90, 180 or 365 days, or a custom whole number from 1 to 36,500. The default is Forever, including existing config files without this field. Save persists the choice; it does not immediately remove history. The server checks at startup and every 24 hours, reading the saved setting each time. No restart is needed for the next sweep to use a changed setting.

An expired snapshot is removed only when nothing still needs it. Current conversation bindings, Plan run bindings, command tasks, Experiment variants, retained trace spans (including pinned traces), and Epoch references in saved Learning evidence protect their snapshots. These references can keep an Epoch indefinitely; retention is not a hard storage cap. Expired conversation history entries without these protections are pruned first. Recent history also retains the snapshot. Reusing an identical snapshot refreshes its last-use timestamp, so an old digest newly captured for work is not collected between capture and binding.

`GET /api/epochs/retention` previews eligible snapshot/history counts. `POST /api/epochs/retention` with `{}` performs the same cleanup using the saved setting. Both return `retentionDays`, `epochsEligible`, `historyEntriesEligible`, `epochsDeleted` and `historyEntriesDeleted`; preview returns zero deleted counts. Zero retention disables both history pruning and snapshot cleanup. Selection and deletion share one SQLite transaction. Retention removes eligible historical prompt content and therefore its detailed diff; trace rollup metrics keep their Epoch IDs. Freed SQLite pages are reused, so the database file need not immediately shrink.

The signed HTTP E2E in `crates/server/tests/it/epoch_retention.rs` emits `target/tmp/epoch_retention.json`; native smoke verifies custom 45-day and Forever values through the Settings API.

### Manual cleanup and current status

Epoch retention Settings loads current statistics and offers **Refresh** and **Clean up now**. Cleanup follows the saved retention period and the same reference protections as the automatic sweep. Save a pending retention change before cleaning. Forever, stale/failed statistics, an operation in progress, or no eligible history/snapshots disables the cleanup action.

The API report's `status` contains current total/protected/eligible Epoch counts, total/eligible conversation-history counts, snapshot payload bytes, eligible payload bytes and the check time. POST returns status **after** deletion; its existing top-level eligibility counts describe candidates **before** deletion. Payload size counts UTF-8 bytes of stored prompt layers, agent snapshots and tool digest; it is not SQLite file size or a promise of immediately reclaimed disk space.

`lastCleanup` persists the latest successful enabled cleanup's time, configured days, deleted Epoch/history counts and deleted payload bytes. Manual and automatic sweeps use the same record. GET, disabled cleanup and failed transactions do not replace it. A successful enabled sweep with no candidates records zero deletions. Cleanup and this record commit atomically, so the UI cannot report a committed deletion that was rolled back. Statistics are a point-in-time view; Refresh obtains a new snapshot.
