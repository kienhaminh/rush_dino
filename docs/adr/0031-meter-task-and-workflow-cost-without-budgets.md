# Meter Task and Workflow cost without USD budgets

Status: superseded by ADR 0033, which removes the daily caps and the spend
ledger. Supersedes ADR 0030.

Tasks and Workflows no longer carry an operator-set USD budget. In real runs the
budget stopped ordinary work rather than runaway work. Each call reserves its
worst-case cost before it runs, so a Task was denied after spending a fraction
of its budget. The denial then left uncertain attempts that the operator had to
settle by hand. Raising the budget from attention added a further command and
another failure mode, without making the cost easier to predict.

The spend ledger still meters every priced provider call. It reserves an
estimate before the call and settles the real cost afterwards. Each settled call
is logged with its origin, source, provider, model, token counts and USD cost. A
Task reports `spentUsd`: the cost of its planner calls and of the Workflows of
its phases and batches. A Workflow reports the cost of its own node calls.
Amounts held for calls still in flight are included until they settle.

Only the daily global and per-Project caps can deny a call. A denied
`agent_session` call still ends its attempt with an uncertain result, and a
denied planner call still moves the Task to attention, now with the reason
"daily spend cap reached". Admission still bounds attempts, nodes, batches,
duration and retries, and the Task phase limit still bounds replanning.

A migration drops `tasks.budget_usd` and removes `max_cost_usd` from stored
Workflow budget snapshots. The Task `set_budget` command, the `budgetUsd` field
of Task drafts, Workflow creation and template runs, and the `budgetReached`
flag are gone. Requests that still send them are rejected as unknown fields. Task
create, update and command digests no longer include a budget, so a replay of any Task
command recorded before this change reports a content conflict.

Agent sessions keep metering each provider call separately (ADR 0030).
Subscription and unpriced models are metered in tokens. Local coding-agent
sessions launched by scripts are not metered yet.
