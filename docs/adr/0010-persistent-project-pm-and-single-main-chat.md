# Persistent Project PMs and one desktop Main chat

Status: accepted; user-surface behavior amended by [0013](0013-ui-actions-run-in-background-sessions.md), agent ownership and session identity superseded by [0024](0024-shared-agents-and-typed-workflow-sessions.md)

## Decision

The operator uses one writable desktop Main conversation. Project buttons carry
structured Project identity and keep the current screen open beside Main.
Desktop conversation creation returns Main idempotently; historical desktop
conversations remain available to read.
Creating a Project assigns a dedicated persistent PM from common baseline
instructions. Ensuring that assignment is idempotent; an existing Project can
request setup or retry through Main.

The PM initializes the Project Library, then manages specialists for that
Project. Database membership determines authority. A specialist inherits the
Project scope and parent run while delegating; it cannot manage teams or Workflows.
PMs cannot control another Project or Main's global team.
PMs receive the installed skill index, Workflow guidance and the Project
context snapshot: Project instructions and approved Spec criteria plus changed
sections. The snapshot refreshes at the Epoch boundaries in ADR 0023.
Project file tools can edit drafts and working documents in their own managed
Library while approved Specs and uploads remain read-only.

Private agent transcripts are execution state. Requests and results visible to
the operator stay in Main. Run identity stores Project and PM ownership, the
origin conversation and the parent run. Workflows store a canonical Project binding
separately from display links. Commands and spend resolve the same bindings.

Requests survive restart through a durable inbox and transcript checkpoints.
Interrupted tools with no recorded result have an unknown outcome and must be
inspected before retry. A result receipt and Main message commit together, so
recovery does not duplicate final messages. Projects run independently while
each PM serializes its own requests.
Operator command tasks use independent execution queues while their visible
transcripts remain in Main. Run updates and their events commit atomically so
parallel tool activity cannot overwrite a pending decision.
Main's model context groups completed tool calls with their results when PM
messages arrive between them. Incomplete tool rounds are withheld from that
context while the full operator transcript remains stored.

## Consequences

- Historical Project user transcripts remain available for reading.
- The operator does not select a PM session or enter a Project conversation.
- A PM must finish initialization before creating specialists.
- Active Project runs and Workflows must be stopped before deleting a Project.
- Provider decisions and document quality remain model assessed; workspace and
  ownership invariants are enforced by code.
