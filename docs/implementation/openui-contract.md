# OpenUI integration contract

This contract coordinates the first production integration. The agent proposes
layout and references; the server resolves immutable snapshots and owns actions.

## Agent input

The existing `message` tool accepts one additional block:

```json
{"type":"openui","source":"root = Panel([Text(\"Task overview\"), TaskOverview(\"tasks\")])","bindings":[{"name":"tasks","kind":"tasks","projectId":"existing-project-id"}]}
```

Binding kinds are `projects`, `tasks`, `workflows`. Names are ASCII identifiers,
at most 32 characters; at most three bindings and 200 rows total. `projectId` is
optional for Main, constrained to the active Project in Project scope. No
model-supplied snapshot values or action targets are accepted.

## Delivered block

`{type:"openui", panel:PanelDocument}` with these camelCase fields:

- `version:1`, `libraryId:"rushdino"`, `libraryVersion:"1"`
- `panelId:string`, `source:string`, `sourceHash:string` (SHA256 of source)
- `snapshotAt:string` (RFC3339), `fallbackText:string`
- `scopeProjectId:string|null`
- `dataBindings:Record<string, PanelBinding>`
- `actions:PanelAction[]`

`PanelBinding` is `{title:string, entityType:"project"|"task"|"workflow",
rows:PanelRow[], counts:PanelCount[]}`. Rows are `{id:string,label:string,status:string}`;
counts are `{label:string,value:number}`. Counts describe the bounded snapshot,
not an implied total beyond the row limit. `PanelAction` is
`{id:string,label:string,entityType:"project"|"task"|"workflow",entityId:string}`.
Each row has an action with id `bindingName:row.id`; source cannot grant actions.
Fallback is generated from these same rows/counts and appended to the tool's
plain text fallback. Source ≤64 KiB; document ≤256 KiB.

## Renderer

Shared offline bundle at `web/dist-panel/panel.html`, copied to web public
`/openui/panel.html` and macOS app `Resources/OpenUI/panel.html` by build scripts.
Components: `Panel(children)`, `Text(text)`, `Metrics(dataRef)`,
`DataTable(dataRef)`, `BarChart(dataRef)`, `Checklist()`.
Templates, preferred over free composition: `TaskOverview(dataRef)` (Metrics,
BarChart, DataTable; tasks binding), `ProjectOverview(dataRef)` (Metrics,
DataTable; projects binding), `WorkflowStatus(dataRef)` (Metrics, BarChart,
DataTable; workflows binding), `ReviewList(dataRef)` (DataTable, Checklist; any
binding). The Worker rejects a kind-specific template on another binding kind.
Table rows expose the server-provided open action. No URLs, arbitrary CSS/HTML,
Query/Mutation, model expressions, assignments or state declarations. Only one
`root` assignment with nested literal component calls and arrays. Worker validates
the AST subset before Renderer receives canonical validated source.

Host mount: `{protocolVersion:1,panel:PanelDocument,generationId:string,
state:{filter:string,sort:"name"|"status",reviewed:boolean},dark:boolean}`.
Bridge: `{protocolVersion:1,panelId:string,generationId:string,eventId:number,
type:"ready"|"stateChanged"|"openEntity"|"fallback"|"resize",body:object}`.
`stateChanged.body={state:PanelState}`; `openEntity.body={actionId:string}`.
`resize.body={height:number}` (integer CSS px, 0–20000) reports the content height
before `ready` and on every change; the web host sizes the frame to it, so the
panel has no inner scroll. Hosts that ignore it keep their own frame height.
Host validates sender, generation, monotonic eventId, payload shape/size.
Native entry is `window.receivePanel(mount)`; web uses parent postMessage.
`ready` means mounted DOM; it does not imply a physical paint.

## Inline UI blocks (ADR 0038)

A reply without a `message` tool call may write catalog components inline in
its Markdown. `RichContent::from_markdown` compiles them into
`{type:"ui", ui:UiBlock}` blocks between the Markdown blocks. `UiBlock` is
`{version:1, nodes:UiNode[], fallbackText:string}`; a node is
`{kind:"element", component, props?, children?}` or `{kind:"text", parts}`,
and every prop or text part is a `UiExpr` tagged by `op` (`lit`, `array`,
`object`, `name`, `member`, `index`, `unary`, `binary`, `cond`, `call`). The
catalog lives in `crates/common/src/inline_ui/catalog.rs`; the model's guide in
`docs/implementation/inline-ui-prompt.txt`, which the system prompt loads when
the `message` tool is present.

Storage writes the block as plain text (its fallback, or "Interactive view"
when that is empty) and a `uiBlocks` sidecar of `{blockIndex, ui}`, beside
`openuiPanels`. Both sidecars index the same `blocks` array. An unsupported
version or mismatched fallback keeps the text.

The web renders `ui` blocks in the page with `web/src/features/inline-ui`.
`State` and `Let` share one scope per message, evaluated in document order;
inputs change `State` locally and are not saved. `SendButton` submits its
message through the chat like the composer and is disabled while a run is
active.

## Backend APIs

Base path: `/api/conversations/:conversationId/messages/:messageId/panels/:panelId`.
All calls use existing authenticated host transport, never iframe/WebKit fetch.

- `GET /state` → `{sourceHash,version,values:{filter,sort,reviewed}}`.
  Initial version 0, values `{filter:"all",sort:"name",reviewed:false}`.
- `PUT /state` body `{sourceHash,expectedVersion,values}` → same response,
  incremented version. A stale version or source hash returns 409. Clients reload
  on conflict, display a readable notice and do not silently overwrite newer state.
- `POST /actions` body `{sourceHash,actionId}` →
  `{kind:"openEntity",entityType,entityId}` after checking the stored panel,
  admitted action and current entity existence/scope. This action is read-only
  and idempotent; it does not create a run. Hosts navigate only after acceptance.

State is persisted per message/panel/source, shared by the local operator's
clients. Changes appear in another client on reopening; no live sync promise.
The panel renders inline in its message, below the agent's text, with no open
button or sheet. Hosts mount it when the message nears the viewport and unmount
it when it scrolls away, reserving the last measured height so the transcript
does not jump; until mounted, the server text snapshot fills that space. Remounting
restores saved state and the same snapshot; it never refreshes data.
Unknown versions, missing assets, parser errors and crashes retain fallback.
Existing input-request forms retain their own broker and rendering contract.
