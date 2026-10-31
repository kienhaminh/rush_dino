# Agents compose documented commands with JEV selecting bounded next steps

Status: accepted; amended by ADR 0016 (no command approvals; the contract field is
`authority`) and [ADR 0033](0033-remove-resource-budgets.md) (no spend or token
budgets). This text is condensed to the decision; the full original is in git
history.

## Context

Exposing every operation as its own model tool grows definition size, intermediate
context and model round trips, and swapping tools for equivalent CLI calls alone
does not fix that. Composition, bounded results and discovery have to be part of
the interface. Separately, the server's lifecycle followed the desktop app.

## Decision

Introduce a scoped headless command interface, backed by the same domain
operations as the desktop and existing tools. The goal is fewer reasoning-model
turns and less intermediate context at equal task quality.

- **One catalog, several adapters.** CLI, `/api/commands/v1/*` and the agent
  `command` tool share one versioned catalog (`crates/common/src/commands/catalog.json`)
  and one admission path. Validation, authorization, transitions and receipts live
  in shared domain operations; adapters add no rules. CLI help, structured
  discovery and JEV candidate descriptions derive from the contract, and schema and
  documentation ship together. A description never grants permission.
- **Command scopes.** Each command has one owning namespace and the canonical
  identity `<scope>.<action>`, the same in CLI, structured calls and traces. A
  namespace is a discovery category, not a grant: each command declares its
  effects, capabilities and resource selectors, and the runtime checks every
  target. Launching (`exec`), controlling an execution (`execution`) and
  orchestrating (`workflow`) stay separate.
- **Authority comes from context.** Caller, Project, conversation, run and
  capabilities derive from authenticated execution context, never from model
  arguments. An agent-launched CLI does not inherit operator authority. Grants are
  task-scoped with explicit lifetimes; anything beyond a grant is refused and the
  agent can ask in chat. Child processes are confined by the platform fence, not by
  working directory.
- **Scripts.** The agent writes short scripts to compose operations. Each
  invocation starts with fresh variables; files, artifacts and explicit process
  sessions carry state. Output is bounded, with mandatory status and failures; a
  script cannot hide a command failure, and failures return partial results
  without automatic rerun or promised rollback.
- **JEV selects, the agent reasons.** At semantic decision points JEV chooses among
  a bounded candidate set built by code from catalog contracts and agent-proposed
  candidates. "No suitable action", "insufficient evidence" and "return to agent"
  are always allowed; uncertainty, no progress or JEV failure return control to
  the reasoning agent. Confidence never grants permission or proves completion.
- **Receipts and versions.** Mutations carry stable request identities: the same
  identity and payload replays its receipt; a different payload is rejected.
  Version conflicts return for re-planning, and uncertain external outcomes stay
  uncertain until reconciled.
- **Traceability.** Every registered command and process execution is a child span
  of its run (ADR 0003); JEV decisions record candidates, state and contract
  versions and the resulting action.
- **Background runtime.** Background mode is explicit; one service owns the server
  and exactly one dispatcher owns each runtime home, so desktop and service never
  both dispatch. Intent and receipts persist before side effects.

Coding execution came first, then Project and Workflow control, then other
capabilities as they show measured benefit.

## Considered options

- **A dedicated tool per operation**: grows the model-facing surface without
  composition; kept only where the interaction justifies it.
- **Unrestricted shell as the control interface**: makes authority and outcomes
  depend on shell parsing and process credentials.
- **A CLI wrapper per endpoint**: does not by itself reduce turns or context.
- **Ask the reasoning agent after every command**: keeps the round trips this
  decision targets.
- **Let JEV generate commands or authorize execution**: selection works over
  supplied candidates; deterministic checks enforce authority.
- **Script variables alive for the whole task**: hidden state in retries and replay.
- **Ship a daemon and replace all tools at once**: couples two changes whose
  effects must be evaluated separately.

## Consequences

The interface can grow without putting every schema in every request; the
performance benefit stays a hypothesis until measured. Schema compatibility,
discovery, capability scopes and service lifecycle become explicit maintenance
responsibilities. JEV adds inference cost and a service dependency, bounded by
fallback to the reasoning agent.
