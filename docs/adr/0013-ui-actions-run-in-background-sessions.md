# UI actions run in background sessions

Status: accepted

## Context

ADR 0010 kept every request and result the operator sees in Main, and Project buttons opened Main beside the current screen. A UI action therefore shared Main's draft, selection, transcript and queue: a Project setup or a disk review held up the next typed message and wrote into the operator's own conversation.

## Decision

- **Main is for typed messages.** A UI action (Project initialization or retry, Spec generation, a machine or disk review) starts a background session with `POST /api/background-runs`, optionally with a Project id.
- **A session of its own.** A background session is a conversation (source `background`) with its own run lane. Main's draft, selection, transcript and queue are untouched. `GET /api/background-runs` lists the sessions, and the Background work sheet shows each one's state, result and failure. A session takes no follow-up message.
- **Who runs it.** A Project's session is a request to the Project's PM, which keeps its private transcript; the run stores its Project, PM and origin conversation, and the origin is the background session. A general session runs the engine directly with the Operator prompt and a one-line note that it executes a UI action. Its request carries a required `kind` (`machine_review`, `disk_review`, `automation_investigation`); a missing or unknown kind, or a kind sent with a Project id, is rejected. The kind fixes a short tool list: `command` for the two reviews, which reach only the read-only `machine.*` commands, and read-only `cron_list` and `cron_manage` for the automation investigation. A conversation without a kind has no tools.
- **Delivery.** A persisted receipt inserts each terminal result into the originating conversation once: Main for typed requests, the session for UI actions. A Project-bound session also appears in Project Activity through the run's Project binding.
- **Learning.** Learning reviews take completed and failed background sessions as evidence and mark them as background work, so the reviewer can discount a templated prompt.
- **Permissions and spend.** A background session inherits the permission mode (ADR 0014) and is capped like any non-interactive run (ADR 0015).

## Amends ADR 0010

These statements of ADR 0010 no longer hold: Project buttons keep the current screen open beside Main; an existing Project requests setup or retry through Main; requests and results visible to the operator stay in Main, which now holds for typed requests only; the operator does not enter a Project conversation, which becomes "the operator can read a background session and cannot write to it". Everything else in ADR 0010 stands.

## Considered Options

- **Keep UI actions in Main**: rejected. They block typed messages and mix machine-made prompts into the operator's conversation.
- **Invisible sessions**: rejected. The operator must see progress and failures, and approvals need a place to appear.
- **Writable background sessions**: rejected. A second place to converse splits the one outward identity; follow-ups go through Main.

## Consequences

- A new kind of general action needs its own declared tool list.
- A tool call that needs approval in a background session fails until the permission modes of ADR 0014 exist.
- `CONTEXT.md` gains **Background session**, and `docs/learning-reviews.md` describes the wider evidence.
