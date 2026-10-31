# Each Task phase can run its candidate in a runnable environment

Status: accepted. Phases 0–4 (runtime, Workflow, data, UI) are built; containers,
Supabase/Neon branches and tailnet publishing are deferred. Known gaps are in
[tech debt](../tech-debt.md#runnable-environments).

## Context

A delivered change was only a diff or a PR. The operator could not open the
result, try it by hand and then accept, revise or discard it without checking it
out themselves, and agents created ad-hoc `git worktree`s from instructions with
no lifecycle, port allocation or cleanup.

## Decision

An **Environment** belongs to a Task phase and outlives the Workflow run that
created it. It has four layers, each enabled only when needed:

1. **Source**: a runtime-owned git worktree on its own branch from a recorded
   base commit, in `<project-folder>/.rushdino/worktrees/<env-id>`. The shell
   fence's writable folders are widened by a per-Environment allowlist, not by
   the Project folder.
2. **Processes**: long-running services launched by the Supervisor as a group,
   outside the 30-minute `exec.process` deadline. They stop on release/TTL, by
   the operator or through `rushdino env`.
3. **Access**: a server-allocated port and a stable
   `http://<env>.<project>.localhost:<proxy>` URL. Whether it goes through the
   shared web listener or a dedicated proxy is the agent's choice (default `auto`).
4. **Data**: an explicit strategy (`none`, a SQLite copy, a Postgres database
   from a template); the prototype never reads or writes the real database.

The repository declares its environment in a committed, versioned
`.rushdino/environment.toml`; new needs add tables rather than change existing
ones. The runtime allocates, tracks, reconciles after restart and collects.
Workflows reach Environments through `environment.*` commands and
`coding_agent.run` with an `environmentId`; validators may probe the URL.
Handoff (draft PR, local merge or discard) is an operator action.

## Considered options

- **Containers or microVMs by default**: deferred. Worktrees plus the existing
  Seatbelt fence cover today's Projects; a container backend is added when a
  Project needs it.
- **Environment owned by the Workflow run**: rejected; the operator tries the
  prototype after the run ends, and a repair phase must reuse it.
- **Agent-created worktrees from instructions**: rejected; nothing owns their
  processes, ports or cleanup.

## Consequences

- Services keep running after a run ends, so the kill switch refuses new
  environment commands but does not stop running services.
- Released and handed-off Environments keep their row for 30 days as an audit
  trail after the worktree and database are removed.
- Running services needs the qualified Supervisor (macOS 26 on Apple silicon).
