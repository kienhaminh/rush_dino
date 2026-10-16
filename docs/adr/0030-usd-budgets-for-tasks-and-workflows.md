# Optional USD budgets for Tasks and Workflows

Status: superseded by ADR 0031, which removes the budgets and keeps per-call
metering. Replaced the fixed token ceilings of Workflows (ADR 0028/0029) and
Tasks with optional, operator-set USD budgets.

Workflows and Tasks no longer carry fixed token ceilings. Token counts mean
little to an operator because prices vary by model, and fixed reservations
rejected ordinary work: one `agent_session` attempt reserved about a million
tokens up front. Admission still bounds attempts, nodes, batches, duration and
retries.

An operator may give a Task or a Workflow a USD budget: on the Task form, or
when running a Workflow template. Without one, work is
limited only by the daily global and per-Project caps. The spend ledger enforces
both budgets on every priced provider call. It compares the lifetime spend
and held estimates of the source with its budget. Workflow node calls count
toward their Workflow. Task planner calls and the Workflows of the Task's phases
and batches count toward the Task. A call that would exceed the budget is
denied. A denied `agent` node pauses its Workflow. A denied call inside an
`agent_session` ends that attempt with an uncertain result, because its tools
may already have had effects. A denied planner call moves the Task to
attention. A Workflow's budget is fixed when it is created. A Task's budget can
be edited while the Task is a draft, and raised with the `set_budget` command
while it needs attention, to any amount above what it has already used or holds.
A Task never changes its cap while it runs, so admitted work is judged against
the budget it started with. Raising a budget does not reconcile an uncertain
attempt: the operator still settles it in the Workflow before resuming the Task.

Agent sessions meter each provider call separately rather than reserving
their whole run before it starts. Their tool loop is bounded by its iteration
limit, repeated-call guard, context compaction and node timeout.

Subscription and unpriced models are metered in tokens and are not capped, as
for the daily caps. Local coding-agent sessions launched by scripts are not
metered yet.

`PilotBudget.max_tokens` remains readable in stored Workflow snapshots, but
nothing enforces it and new snapshots record zero.
