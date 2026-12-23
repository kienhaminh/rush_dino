# Background and auxiliary prompts

Rust embeds these files at compile time. Keep whitespace, including leading and trailing newlines, intentional. Templates passed to `format!` use `{}` or named fields such as `{history}`. Double braces in those templates produce literal braces. The callers assemble the evidence, message roles and model settings.

| Prompt | Caller |
| --- | --- |
| [Conversation compaction](compaction.md) | [History summarizer](../../../agent/src/conversation/compaction.rs) |
| [Web page instructions](web-page-system.md) and [page input](web-page-user.md) | [Web extraction](../../../agent/src/web_page.rs) |
| [Scheduled Board follow-up](follow-up.md) | [Inbox dispatcher](../../../agent/src/team/inbox_dispatcher/follow_up.rs) |
| [Follow-up authorization](authorization/follow-up.md) | [Scheduling tool](../../../agent/src/tools/follow_up.rs) |
| [Event trigger condition](trigger-condition.md) | [Trigger condition check](../../../agent/src/runtime/trigger_condition.rs) |
| [Who hears a group message](group-hearing.md), when Jev is not connected | [Group quick read](../../../agent/src/team/groups/hearing.rs) |
| [A page's question](page-answer.md) and [the check of a page's action](authorization/page.md) | [Page requests](../../../agent/src/engine/page_requests.rs) |
| [Bot creation](authorization/bot-creation.md) and [administration](authorization/bot-admin.md) | [Bot access](../../../agent/src/team/ops/bot_access.rs) |
| [Shell](authorization/shell.md) and [connector](authorization/connector.md) authorization | [Shell tool](../../../agent/src/tools/bash_widen.rs) and [MCP tools](../../../server/src/mcp_manager/tools.rs) supply the [boundary reviewer](../../../agent/src/safety/boundary_review.rs) |
| [Judge questions and criteria](judge/) | [Jev](../../../agent/src/jev.rs) and [Dream judge](../../../dreaming/src/judge.rs). Each question has matching `-true` and `-false` criteria. |

## [Dreaming](dreaming/)

| File prefix | Caller |
| --- | --- |
| `chat-memory`, `experience`, `extract` | [Chat memory](../../../dreaming/src/chat_memory.rs), [experience review](../../../dreaming/src/experience.rs), [observation gathering](../../../dreaming/src/gather.rs) |
| `investigate`, `propose` | [Issue investigation](../../../dreaming/src/issues/investigate.rs), [consolidation](../../../dreaming/src/consolidate/propose.rs) |
| `comprehend`, `rephrase`, `team-`, `regression-` | [Guidance comprehension and synthesis](../../../dreaming/src/comprehend.rs) |
| `research`, `skill-proposal`, `simulation` | [Research](../../../dreaming/src/research.rs), [skill proposals](../../../dreaming/src/skill_proposals.rs), [behavior checks](../../../dreaming/src/behavior.rs) |
