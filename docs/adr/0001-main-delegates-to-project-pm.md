# Main delegates to a per-project PM conversation

Status: superseded by [0010](0010-persistent-project-pm-and-single-main-chat.md)

Work is organised in two levels. **Main** (the global main chat) receives requests, routes them into the matching project's conversation, and allocates budget across projects; it does not execute project work itself. Each project has its own conversation driven by a **PM**, which splits the request and either delegates directly to agents (chosen by claim tags) or builds a Workflow. The PM reports back to Main when done, blocked, or needing a decision above its authority. The user may also message a project conversation directly; Main then receives a summary.

This replaces the single `main` conversation model (migration 020) for project work: project context (folders, playbooks, history) and runs stay attached to the right project instead of the agent guessing from one shared thread.

## Considered Options

- **One global agent with project context injected per turn**: rejected; histories mix across projects and runs cannot be attributed reliably.
- **A distinct PM agent definition per project**: rejected; all projects share one default PM definition with per-project overrides, so improving the PM improves every project.
- **A "director" persona for Main**: rejected as over-engineered; Main is a router and monitor, not a role-played executive.

## Consequences

- Not every request becomes a Workflow: the PM decides (prompt guidance, not code rules) whether to delegate directly or build a Workflow. Direct delegations appear as lightweight Activity items, not Workflows.
- Messages from Main into a project conversation are labelled as such.
