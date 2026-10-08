# Main selects shared teammates by role

Status: accepted; supersedes the permanent Project PM ownership in ADR 0010 and ADR 0024.

## Decision

A Project owns context and durable work, not a designated PM. Creation does not
assign Rex or create an agent definition. Main coordinates requests in a separate,
Project-scoped transcript and selects an existing teammate for the task using its
mission tags and capabilities. The starter roles are Rex (PM/coordination), Ankylo
(Code), Bronto (Planning), Parasaur (Writing), Stego (Research) and Triceratops
(Review). Rex is selected when coordination is useful, rather than receiving every
Project request.

Main can handle simple work directly, delegate focused work, or create a durable
Workflow. Main synthesizes teammate results into one operator-facing answer instead of concatenating or forwarding their reports. Raw replies remain evidence in isolated sessions, inbox history and traces. Full original material is included only when the operator asks for it.

Each execution retains its Project binding, policy, budget, trace,
cancellation and result receipt. Sharing an agent definition never shares another
Project's transcript or permissions. Team administration still requires explicit
operator intent.

## Compatibility

New Project runs use `project_main` provenance and a `project-main-<projectId>`
execution session. The origin delivery session is recorded separately so questions
return to the operator socket and results remain in the originating conversation. Legacy PM assignments remain only while their active runs drain;
their specialist sessions and historical transcripts are retained after retirement.
They do not authorize new PM assignments. The PM setup endpoint and tool action are removed; clients submit
Project work through the normal run/background-run interfaces.
Legacy execution keeps its captured prompt and capabilities, or the bundled PM
contract for an unstarted pristine Rex request. Final result delivery retires an
idle legacy assignment in the same transaction, including failures and aborts.

A Main conversation still bound to the retired assigned-PM prompt refreshes its
Epoch on its next turn. Rebinding retains the old snapshot and binding history;
messages are not reset. Other prompt edits keep the normal compaction/reset
boundary, and an already-running turn keeps its captured Epoch.

The pristine bundled Rex definition upgrades to advisory coordination instructions
and a bounded specialist tool list. Customized definitions keep their existing
instructions and configuration; removed teammates are not recreated.

Main snapshots without the response-synthesis contract refresh once before their next turn. Project coordinator sessions refresh before a new request; an interrupted request keeps its captured snapshot. The upgrade preserves messages and historical Epoch bindings.
