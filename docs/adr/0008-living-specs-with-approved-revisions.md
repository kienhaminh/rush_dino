# Specs are living documents changed through approved revisions

Status: accepted

## Context

Agents working in a Project miss constraints they were never shown and drift from what the operator asked for. Each Project needs a binding statement of what each feature or area must do, one the PM plans against and the Verifier scores against, and it must still be binding after the request that produced it is done.

## Decision

A **Spec** describes one feature or area of a Project (for non-code Projects, a recurring deliverable or standing question) and lives for as long as that area does. It changes only through **Spec revisions**:

- **Draft, then immutable.** A draft is edited in place. Once the operator approves it, it becomes an immutable revision, and every later change is a new revision that needs approval again. A Spec has at most one open revision (draft or submitted), based on the approved revision at the time it opens; since only that revision can be approved next, revisions form a single line and nothing is rebased. Approval refuses a revision whose base is not the current revision.
- **The revision is the change unit.** A request that alters an approved Spec's goal, scope, or acceptance criteria is proposed as a new revision and waits for approval before execution. The revision's diff is the change proposal, approving it is the gate, and its criteria are the Verifier's criteria. Changes that only concern implementation need no revision; the PM decides whether uncovered areas get a new Spec, and the operator can require one.
- **The DB owns approval.** Spec text is Markdown in the Library's managed folder, so agents read and search it like any Document. Status, revision number, approver, and content hash live in the DB. Writes to an approved revision's file are refused, and a hash mismatch from an outside edit is detected.
- **Enforced structure.** A Spec has Goal, Scope / Non-goals, Acceptance criteria with stable ids (`AC-1`, ...), and optional Context and Open questions. A draft cannot be submitted for approval while it has open questions.
- **Bound to the work.** A Workflow declares the approved revisions it implements and is admitted only if every `AC-n` of them is covered by a node or explicitly marked out of scope for that Run; a Run keeps the revision it was admitted on. A scheduled run admits its copied Workflow against the current approved revisions: the copy is rebound to them, and admission fails, failing the cron run, when a bound Spec has no approved revision or a criterion is now uncovered; the fix is revising the source Workflow. Direct delegations bind no Spec and are not verified against one; work that must satisfy a Spec goes through a Workflow. The Verifier scores each `AC-n`, and output that departs from an approved revision without a new revision raises a **Spec drift** Issue.
- **Included in Project context.** Approved Spec criteria and changed sections, together with Project instructions, are captured in the Project's Epoch and refreshed at the boundaries described in ADR 0023. The full Spec text remains available through the Library.
- **Retired, not deleted.** When an area goes, the operator retires its Spec from the desktop app; agents can only ask. Retiring is refused while a revision awaits approval, rejects an open draft, and is reversible. A retired Spec keeps its slug, revisions and drift Issues; its file moves to `specs/retired/<slug>.md` and stays read-only, it is excluded from new Project context and cannot be bound by a new Workflow, while a running Run keeps its revision. Reinstating restores the file and makes the approved revision available to Project context and new Workflow bindings.

## Considered Options

- **One Spec per request, closed when done**: rejected. A closed Spec either stops binding, which leaves nothing to detect drift against, or keeps binding, which makes it a living Spec under a worse name. Closed Specs for the same area pile up, contradict each other, and none of them is authoritative.
- **Separate change proposals or deltas beside living Specs (OpenSpec style)**: rejected. Approved immutable revisions already provide the proposal, the gate, and the criteria.
- **Edit approved Specs in place**: rejected. A running Run would be scored against criteria it never saw, the record of what the operator approved would be lost, and nothing would stop an agent from changing a Spec after approval.
- **Approval status in frontmatter**: rejected. An agent that can write the file could approve its own Spec.

## Consequences

- `GLOSSARY.md` gains **Spec**, **Spec revision**, **Spec drift**, **Document**, **Library**, **Glossary**, **Decision**, and **Knowledge**.
- The Project context layer includes approved Spec criteria and changed sections; all Spec text remains in the Library for search and reading.
- `GLOSSARY.md`: **Spec revision** is recorded per Workflow, not per Activity; **Spec** gains its retired state.
- When Playbooks (ADR 2) exist, whether a Stage requires a Spec is decided there.
