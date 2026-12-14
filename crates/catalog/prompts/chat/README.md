# Chat prompts

The agent embeds these files with `include_str!`. Keep fragments free of leading and trailing whitespace, including a final newline. Rust supplies the separators. In a `format!` template, preserve placeholders and escape literal braces as `{{` and `}}`.

## System message order

1. Fresh databases and the fallback Main template share `main-personality.md` and `main-rules.md` via `common/src/bot_identity.rs`. Existing profiles keep their own values. `system_prompt.rs` renders the live bot name, editable personality, optional temperament, core rules and configured bot rules. `main-personality.md` supplies Main's default body.
2. `engine/bootstrap.rs` adds active tool guides. Direct desktop turns can add skill discovery, planning, analysis, proposal, delegation, board guidance, the bot's role and group chat guidance. Available tools and audience determine which sections apply. The Space path follows when present.
3. `TurnContext::prepare` adds applicable operator pins, any UI action instruction, the reply hint for the surface, admitted skill snapshots, activated policy revisions and channel group guidance. `reply_surface.rs` combines the shared reply guidance, delivery instructions and failure guidance.

## Separate inputs

Board rows, handoffs, operator excerpts, channel memory and recent discussion arrive as temporary history. Fresh installs use the welcome text in the initial notification and the onboarding message. Inbox turns use the relevant greeting, teammate, group, card or channel template. Rust supplies message metadata, excerpts and task details. Repository guidance accompanies tool results when the agent encounters a repository's instruction files.

## Inbox and scheduled runs

Direct channel requests use [channel-message](channel-message.md). A teammate working on an outside request keeps the outside boundary and uses [channel-relay](channel-relay.md) for the private handoff. Follow-ups retain [inbox-follow-up](inbox-follow-up.md).

At admission, choose [routine-origin](routine-origin.md) for chat delivery or [routine-private](routine-private.md) for a peer run with no destination. Append [routine-quiet](routine-quiet.md) only if completion handles silence.
