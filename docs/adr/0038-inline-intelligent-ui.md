# Inline Intelligent UI in agent replies

Status: accepted

## Decision

An agent can write interface components directly in its final reply. The reply
stays Markdown; a line that starts with a known component tag, such as
`<Metric label="Failed" value={3} />`, begins an interface block that runs until
its top-level elements close. Prose and components alternate freely in one
message. Code fences, unknown tags and lowercase HTML stay ordinary text.

When the reply is recorded, the server compiles it in `rushdino_common::inline_ui`
into `ui` rich-content blocks between the Markdown blocks. The compiler is pure:
no database, network or tool context. It repairs rather than rejects. Unclosed
elements close at the end of the reply, an unknown nested component, an unknown
prop or an invalid literal is dropped, and each repair is recorded as a
diagnostic that goes to tracing, never to the UI. A reply with no component tags
compiles exactly as before.

The catalog is fixed and versioned: layout (`Stack`, `Grid`, `Section`,
`Divider`), content (`Heading`, `Text`, `Badge`, `Metric`, `Progress`,
`Callout`, `List`, `Table`), charts (`BarChart`, `LineChart`, `PieChart`),
inputs (`Slider`, `Select`, `Toggle`, `Choice`, `TextInput`), `SendButton`, and
the state declarations `State` and `Let`. Spacing and tone are design tokens,
never raw CSS.

Props take a quoted string, a bare flag, or `{expression}`. The expression
language is data plus arithmetic: literals, arrays, objects, names declared by
`State`/`Let`, member access, unary and binary operators, the conditional
operator and a short list of pure functions. It has no loops, assignment,
lambdas, network, HTML or JavaScript. The compiler bounds source size, element
and expression depth, node count and literal sizes. This bound, not a sandbox,
is the security boundary: the compiled block is data that the client
interprets, so it renders in the page with the app's own components instead of
an iframe, and nothing the model wrote executes.

`State` declares a named value with an initial literal; inputs bind to it by
name, and `Let` derives values from it. State lives in the message: every block
of one reply shares it, and interaction recomputes locally without a model call.
`SendButton` posts its evaluated `message` as an ordinary user message in the
same conversation after the operator clicks it; the agent sees it as the next
turn. Inputs never call the agent on their own. The input-request broker is not
used, because nothing awaits an answer once the reply is recorded.

Data in an inline block is authored by the model and is presentation, not a
record: it never creates actions, identifiers or Open buttons. Authoritative
Project, Task and Workflow snapshots with admitted Open actions remain the
`message` tool's OpenUI panels from [ADR 0034](0034-shared-openui-panels.md),
which this decision supersedes as the default way to present a reply but keeps
for entity snapshots.

Each `ui` block carries a text fallback evaluated at the initial state.
Storage keeps transcripts readable by older binaries the way 0034 does: the
`blocks` array holds the fallback as plain text and a sibling `uiBlocks`
extension maps block indices to the compiled block. Clients that do not know
the `ui` block, including the current macOS app, show the fallback text.

## Limits

Compilation happens once, when the reply is recorded. The web chat shows a
reply only when it lands, so readers never see raw tags; a client that streams
reply text will need to hide component lines until the message lands, and
streaming compilation is later work. The web evaluator mirrors the Rust one;
`crates/common/src/inline_ui/parity_cases.json` holds both to the same answers.
Input values are not saved: reopening a message starts from the declared
initial state. The macOS app shows the fallback text until it gains a native
renderer. No `AppBlock`-style escape hatch exists.
