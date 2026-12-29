# Chat prompts

[runtime_prompt](../../agent/src/engine/system_prompt.rs) starts with the bot's Markdown identity from SQLite and appends the shared rules in [system.md](system.md). [TurnContext::prepare](../../agent/src/engine/context.rs) keeps the directory title and description out of the stable prefix and adds delivery guidance under `# Environment` when needed. Pinned instructions, selected skills and policies follow the stable prefix.

The [tool registry](../../agent/src/tool_registry.rs) selects the initial menu from the tools allowed for the current environment. Tool-specific guidance travels with the corresponding definition. Keep chat history and event messages separate from the stable system prefix. A [heartbeat](jobs/heartbeat.md) is an ordinary incoming message.

## Editing templates

The [build script](../build.rs) compiles each top-level heading into a string literal. For example, `# Arguments true` in [judge-tools.md](jobs/judge-tools.md) becomes `rushdino_common::prompt!(judge_tools.arguments_true)`. Chat callers can use the same macro as `chat_prompt!`. Use a unique file stem and preserve format placeholders. Section bodies are trimmed. Keep any required outer whitespace at the call site with `concat!`.

System, provider, compaction, heartbeat, page answer and authorization prompts are embedded whole with `include_str!`. Rebuild after editing.

## Background and auxiliary prompts

Rust embeds these files at compile time. Keep whitespace, including leading and trailing newlines, intentional. Templates passed to `format!` use `{}` or named fields such as `{history}`. Double braces in those templates produce literal braces. The callers assemble the evidence, message roles and model settings.

| Prompt | Caller |
| --- | --- |
| [Conversation compaction](jobs/compaction.md) | [History summarizer](../../agent/src/conversation/compaction.rs) |
| [Web page instructions](jobs/web-page.md) | [Web extraction](../../agent/src/web_page.rs) |
| [Heartbeat wake](jobs/heartbeat.md) | [Heartbeat scheduler](../../agent/src/runtime/heartbeat/wake.rs) |
| [A page's question](jobs/page-answer.md) and [the check of a page's action](jobs/authorization/page.md) | [Page requests](../../agent/src/engine/page_requests.rs) |
| [Bot creation](jobs/authorization/bot-creation.md) and [administration](jobs/authorization/bot-admin.md) | [Bot access](../../agent/src/team/ops/bot_access.rs) |
| [Shell](jobs/authorization/shell.md) and [connector](jobs/authorization/connector.md) authorization | [Shell tool](../../agent/src/tools/bash_widen.rs) and [MCP tools](../../server/src/mcp_manager/tools.rs) supply the [boundary reviewer](../../agent/src/safety/boundary_review.rs) |
| [Tool](jobs/judge-tools.md) and [channel](jobs/judge-channel.md) criteria | [Jev](../../agent/src/jev.rs) uses [memory filtering and review](jobs/judge-memory.md) for recall. Other questions can use matching true and false criteria. |

[Dreaming](../../dreaming/src/lib.rs) maintains existing memory locally without model prompts.
