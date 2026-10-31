# Remove resource budgets

Status: accepted. Supersedes the spend-cap ADR 0015 and the cost-metering ADR 0031 (both removed; see git history).

RushDino no longer budgets spend or tokens. The daily USD caps, the spend
ledger, Project caps and the Workflow reservation ledger are gone. The caps
stopped ordinary work more often than runaway work. Each call reserved a
worst-case estimate, so caps tripped well before the real spend reached them.
Denied calls then left uncertain attempts for the operator to settle. Runaway
work is now bounded by the controls that already stop it: the kill switch,
auto-pause after repeated failures, attempt and node limits, wall-time
deadlines and output limits.

## What is removed

- **Config.** `limits.daily_usd_global`, `limits.daily_usd_per_project` and
  `experiments.daily_usd`. Old `config.toml` files that still set them load;
  the keys are ignored.
- **API.** `GET /api/limits/today`, Project `dailyUsdCap` and the Project caps
  route, `budgetExceeded` on HTTP chat replies and on the WS
  `assistant_message`, and the `budget_exceeded` error code. Command Task
  views drop `consumed.tokens` and `meteredAs`; reconciliation `cost` keeps
  only `processUsage: "not metered"`. Tasks no longer report `spentUsd`.
- **Prechecks.** Experiment and global cap stops for Trials, and the cron,
  inbox, Project-result and command-admission cap checks.
- **Workflow budgets.** The per-attempt reservation ledger and its
  settlement, and the `max_tokens`, `max_active_processes` and `max_cost_usd`
  limit fields. Node token ceilings are gone; checks against a model's context
  window stay.
- **Tables.** `spend_ledger`, `project_limits` and `work_budget_ledger`.
  `workflow_attempts` loses its foreign key to the reservation ledger.

## What stays

- The kill switch. Autonomous provider calls run inside a kill-switch scope
  (`safety::guarded`). They are refused while the switch is engaged and
  dropped when it engages mid-call. Operator-present turns keep answering;
  delegations and tool-driven turns nested inside them stay killable.
- Trace purpose. Each provider call is still attributed to its purpose
  (`purpose::within`); the spend scope no longer carries it.
- Auto-pause, `usage_metrics`, per-span trace cost and the pricing table used
  for Metrics.
- Workflow limits stored in `works.budget_limits_json`: `max_attempts`,
  `max_planning_attempts`, `max_wall_time_seconds`, `max_workflow_nodes`,
  `max_output_bytes` and `max_artifact_bytes`. Snapshots that still carry
  removed fields decode.
- The attempt limit now counts the Workflow's `workflow_attempts` rows when a
  node is claimed. Reaching it fails the Workflow with
  `attempt_limit_reached`. Planning attempts were never reserved, so
  `max_planning_attempts` is still not enforced.
- Command Task admissions, process deadlines and process admission limits.

## Cost visibility

A Workflow's `spentUsd` is the sum of `cost_micro_usd` over its trace spans.
Trace retention removes unpinned spans, so the figure covers retained spans
only. Task planner calls are not traced with a Workflow, so Tasks no longer
report a cost.

## Compatibility

Workflows paused with reason `budget_exhausted` before this change can still
be resumed. Stored spans and Workflow failure reasons that recorded
`budget_exceeded` still decode as `FailureClass::BudgetExceeded`; nothing new
produces it. The command catalog loses the spend-cap precondition and the
`budget_exceeded` completion signal, so the catalog hash changes.
