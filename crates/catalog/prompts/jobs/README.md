# Background and auxiliary prompts

Rust embeds these files at compile time. Keep whitespace, including leading and trailing newlines, intentional. Templates passed to `format!` use `{}` or named fields such as `{history}`. Double braces in those templates produce literal braces. The callers assemble the evidence, message roles and model settings.

| Prompt | Caller |
| --- | --- |
| [Conversation compaction](compaction.md) | [History summarizer](../../../agent/src/compaction.rs) |
| [Web page instructions](web-page-system.md) and [page input](web-page-user.md) | [Web extraction](../../../agent/src/web_page.rs) |
| [Scheduled Board follow-up](follow-up.md) | [Inbox dispatcher](../../../agent/src/inbox_dispatcher/follow_up.rs) |
| [Follow-up authorization](authorization/follow-up.md) | [Scheduling tool](../../../agent/src/tools/follow_up.rs) |
| [Bot creation](authorization/bot-creation.md) and [administration](authorization/bot-admin.md) | [Bot access](../../../agent/src/team_ops/bot_access.rs) |
| [Shell](authorization/shell.md) and [connector](authorization/connector.md) authorization | [Shell tool](../../../agent/src/tools/bash_widen.rs) and [MCP tools](../../../server/src/mcp_manager/tools.rs) supply the [boundary reviewer](../../../agent/src/boundary_review.rs) |
| [Judge questions and criteria](judge/) | [Jev](../../../agent/src/jev.rs) and [Dream judge](../../../agent/src/dreaming/judge.rs). Each question has matching `-true` and `-false` criteria. |

## [Dreaming](dreaming/)

| File prefix | Caller |
| --- | --- |
| `chat-memory`, `experience`, `extract` | [Chat memory](../../../agent/src/dreaming/chat_memory.rs), [experience review](../../../agent/src/dreaming/experience.rs), [observation gathering](../../../agent/src/dreaming/gather.rs) |
| `investigate`, `propose` | [Issue investigation](../../../agent/src/dreaming/issues/investigate.rs), [consolidation](../../../agent/src/dreaming/consolidate/propose.rs) |
| `comprehend`, `rephrase`, `team-`, `regression-` | [Guidance comprehension and synthesis](../../../agent/src/dreaming/comprehend.rs) |
| `research`, `skill-proposal`, `simulation` | [Research](../../../agent/src/dreaming/research.rs), [skill proposals](../../../agent/src/dreaming/skill_proposals.rs), [behavior checks](../../../agent/src/dreaming/behavior.rs) |
