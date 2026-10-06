# Self-improvement is risk-tiered and judged by user signal

Status: accepted

The automatic destructive memory-cleanup policy below is superseded by [ADR 0022](0022-memory-retains-evidence-in-one-graph.md); other improvement policies remain accepted.

The system proposes improvements to skills, agent prompts (including the default PM), memory (pruning redundant entries), user personalisation, and Playbooks, driven by Issues and metrics. Low-risk changes (memory cleanup, employee-agent skill or prompt tweaks) apply automatically with a changelog entry and one-click revert. High-risk changes (Main or PM prompts, Playbook structure, agent permissions or tools, deleting important memory) wait for user approval.

A change is judged by comparing before/after on user feedback and the rate of wrong or unwanted results over N runs; where explicit feedback is absent, Verifier results stand in, and silence counts as acceptance only for output the user actually saw. A worse result rolls back automatically.

## Considered Options

- **Replaying past runs against the new version**: rejected; agents act on the real machine, so replay is costly and has side effects.
- **Canary traffic split**: rejected; volume per agent is too low and the user's own judgement is the ground truth.
- **Approve everything**: rejected; conflicts with running 24/7 with minimal user involvement.

## Consequences

- Personalisation uses explicit 👍/👎 plus implicit signals (the user correcting or contradicting an agent in chat), distilled into user preferences in memory.
- 24/7 safety: daily budgets per project and globally, auto-pause of a Playbook or agent after N consecutive failures, a global kill switch, and macOS notifications only when the user is needed.
