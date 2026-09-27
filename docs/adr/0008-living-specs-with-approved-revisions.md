# Specs are living documents changed through approved revisions

Status: accepted

## Context

Agents working in a Project miss constraints they were never shown and drift from what the operator asked for. Each Project needs a binding statement of what each feature or area must do, one the PM plans against and the Verifier scores against, and it must still be binding after the request that produced it is done.

## Decision

A **Spec** describes one feature or area of a Project (for non-code Projects, a recurring deliverable or standing question) and lives for as long as that area does. It changes only through **Spec revisions**:

- **Draft, then immutable.** A draft is edited in place. Once the operator approves it, it becomes an immutable revision, and every later change is a new revision that needs approval again. Revisions of one Spec form a single line; a draft based on an older revision rebases onto the latest approved one before it can be submitted.
- **The revision is the change unit.** A request that alters an approved Spec's goal, scope, or acceptance criteria is proposed as a new revision and waits for approval before execution. The revision's diff is the change proposal, approving it is the gate, and its criteria are the Verifier's criteria. Changes that only concern implementation need no revision; the PM decides whether uncovered areas get a new Spec, and a Playbook or the operator can require one.
- **The DB owns approval.** Spec text is Markdown in the Library's managed folder, so agents read and search it like any Document. Status, revision number, approver, and content hash live in the DB. Writes to an approved revision's file are refused, and a hash mismatch from an outside edit is detected.
- **Enforced structure.** A Spec has Goal, Scope / Non-goals, Acceptance criteria with stable ids (`AC-1`, ...), and optional Context and Open questions. A draft cannot be submitted for approval while it has open questions.
- **Bound to the work.** Each Activity records the Spec revisions it worked against, and a Run keeps the revision it started on. A Plan is admitted only if every `AC-n` of its bound revisions is covered by a node or explicitly marked out of scope for that Run. The Verifier scores each `AC-n`, and output that departs from an approved revision without a new revision raises a **Spec drift** Issue.
- **Pinned narrowly.** The acceptance criteria and changed sections of every approved revision in the Project are pinned into the Project's Epoch, not the full text. Pinning or approving past the pinned token cap is refused and never truncated.

## Considered Options

- **One Spec per request, closed when done**: rejected. A closed Spec either stops binding, which leaves nothing to detect drift against, or keeps binding, which makes it a living Spec under a worse name. Closed Specs for the same area pile up, contradict each other, and none of them is authoritative.
- **Separate change proposals or deltas beside living Specs (OpenSpec style)**: rejected. Approved immutable revisions already provide the proposal, the gate, and the criteria.
- **Edit approved Specs in place**: rejected. A running Run would be scored against criteria it never saw, the record of what the operator approved would be lost, and nothing would stop an agent from changing a Spec after approval.
- **Approval status in frontmatter**: rejected. An agent that can write the file could approve its own Spec.

## Consequences

- `CONTEXT.md` gains **Spec**, **Spec revision**, **Spec drift**, **Document**, **Library**, **Pinned Document**, **Glossary**, **Decision**, and **Knowledge**.
- Specs grow over time; the pinned token cap forces the PM to choose sections instead of loading whole Specs.
