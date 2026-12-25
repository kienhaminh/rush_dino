# RushDino prompt and tool catalog

Edit the files here and rebuild the server. Rust embeds the Markdown and compiles the YAML into the tool definitions used in model requests. There is no runtime directory to install.

## Prompts

| Start here | What it controls |
| --- | --- |
| [Core](prompts/chat/core.md) · [Chat assembly](prompts/chat/README.md) | Shared rules, identity, Main and teammate guidance, groups, channels and delivery |
| [Tool guidance](prompts/tools/) | Git rules, Codex capability guidance and conditional tool search hints |
| [Recovery](prompts/recovery/) | Retry, interruption and teammate failure messages |
| [Background jobs](prompts/jobs/README.md) | Compaction, authorization, follow-ups, web extraction, Dreaming and evaluations |
| [Media](prompts/media/) | Image worker instructions and dictation |
| [Provider prompts](prompts/providers/) | Provider-specific identity, kept out of the shared chat prompt |
| [Bundled skills](skills/) | Versioned skill packages installed into the operator's home and loaded separately |

[TurnContext::prepare](../agent/src/engine/bootstrap.rs) selects and orders the chat fragments. Preserve whitespace and format placeholders when editing templates. Names, personality overrides, pins, selected skills, workspace context and other live data come from the current turn or storage.

## Tool schemas

The YAML defines the name, description and JSON Schema parameters. Optional `discovery` fields feed search ranking and candidate summaries. They stay out of the model's tool schema. The [registry](../agent/src/tool_registry.rs) filters tools for each turn, selects the [peer](tools/variants/manage_bots_peer.yaml), [roster](tools/variants/manage_bots_roster.yaml) and [outside chat](tools/variants/memory_outside.yaml) variants, and removes unavailable channel fields. [MCP](../server/src/mcp_manager/tools.rs) obtains its tools from connected servers at runtime.

| Tool | Implementation |
| --- | --- |
| [app_guide](tools/app_guide.yaml) | [AppGuideTool](../agent/src/tools/app_guide.rs) |
| [bash](tools/bash.yaml) | [ShellExecTool](../agent/src/tools/bash.rs) |
| [browser](tools/browser.yaml) | [BrowserTool](../server/src/agent_tools/browser.rs) |
| [channel_delivery](tools/channel_delivery.yaml) | [ChannelDeliveryTool](../agent/src/tools/channel_delivery.rs) |
| [channel_history](tools/channel_history.yaml) | [ChannelHistoryTool](../server/src/agent_tools/channel_history.rs) |
| [channel_memory](tools/channel_memory.yaml) | [ChannelMemoryTool](../server/src/agent_tools/channels.rs) |
| [channel_profile](tools/channel_profile.yaml) | [ChannelProfileTool](../server/src/agent_tools/channel_profile.rs) |
| [channel_react](tools/channel_react.yaml) | [ChannelReactTool](../server/src/agent_tools/channel_react.rs) |
| [channel_roles](tools/channel_roles.yaml) | [ChannelRolesTool](../server/src/agent_tools/channels.rs) |
| [channel_schedule](tools/channel_schedule.yaml) | [ChannelScheduleTool](../server/src/agent_tools/channel_schedule.rs) |
| [channel_send](tools/channel_send.yaml) | [ChannelSendTool](../server/src/agent_tools/channel_send.rs) |
| [codex_request_guide](tools/codex_request_guide.yaml) | [CodexRequestGuideTool](../server/src/agent_tools/codex_request_guide.rs) |
| [context_handoff_read](tools/context_handoff_read.yaml) | [ContextHandoffReadTool](../agent/src/tools/context_handoff.rs) |
| [context_handoff_write](tools/context_handoff_write.yaml) | [ContextHandoffWriteTool](../agent/src/tools/context_handoff.rs) |
| [context_map](tools/context_map.yaml) | [ContextMapTool](../agent/src/tools/context_map.rs) |
| [context_source](tools/context_source.yaml) | [ContextSource](../server/src/agent_tools/context_source.rs) |
| [edit](tools/edit.yaml) | [FileEditTool](../agent/src/tools/file_edit.rs) |
| [follow_up](tools/follow_up.yaml) | [FollowUpTool](../agent/src/tools/follow_up.rs) |
| [generate_image](tools/generate_image.yaml) | [GenerateImageTool](../agent/src/tools/generate_image.rs) |
| [git_remote](tools/git_remote.yaml) | [GitRemoteTool](../agent/src/tools/git_remote.rs) |
| [github](tools/github.yaml) | [GithubTool](../agent/src/tools/git_remote.rs) |
| [glob](tools/glob.yaml) | [GlobSearchTool](../agent/src/tools/glob_search.rs) |
| [grep](tools/grep.yaml) | [GrepSearchTool](../agent/src/tools/grep_search.rs) |
| [group_chat](tools/group_chat.yaml) | [GroupChatTool](../agent/src/tools/group_chat.rs) |
| [manage_bots](tools/manage_bots.yaml) | [ManageBotsTool](../agent/src/tools/manage_bots.rs) |
| [memory](tools/memory.yaml) | [MemoryTool](../agent/src/tools/memory.rs) |
| [message_bot](tools/message_bot.yaml) | [MessageBotTool](../agent/src/tools/message_bot.rs) |
| [preview_html](tools/preview_html.yaml) | [RenderPreview](../server/src/agent_tools/vision.rs) |
| [read](tools/read.yaml) | [FileReadTool](../agent/src/tools/file_read.rs) |
| [render_ui](tools/render_ui.yaml) | [RenderUiTool](../agent/src/tools/render_ui.rs) |
| [request_user_input](tools/request_user_input.yaml) | [RequestUserInputTool](../agent/src/tools/request_user_input.rs) |
| [routines](tools/routines.yaml) | [RoutinesTool](../agent/src/tools/routines.rs) |
| [runtime](tools/runtime.yaml) | [RuntimeTool](../agent/src/tools/runtime.rs) |
| [send_user](tools/send_user.yaml) | [SendUserTool](../agent/src/tools/send_user.rs) |
| [skill_load](tools/skill_load.yaml) | [SkillLoadTool](../agent/src/tools/skill_load.rs) |
| [skill_search](tools/skill_search.yaml) | [SkillSearchTool](../agent/src/tools/skill_search.rs) |
| [space](tools/space.yaml) | [SpaceTool](../server/src/agent_tools/spaces.rs) |
| [subagent](tools/subagent.yaml) | [SubagentTool](../agent/src/tools/subagent.rs) |
| [team_tasks](tools/team_tasks.yaml) | [TeamTasksTool](../agent/src/tools/team_tasks.rs) |
| [tool_search](tools/tool_search.yaml) | [Search](../agent/src/tool_search.rs) |
| [update_plan](tools/update_plan.yaml) | [UpdatePlanTool](../agent/src/tools/update_plan.rs) |
| [update_status](tools/update_status.yaml) | [UpdateStatusTool](../agent/src/tools/update_status.rs) |
| [video](tools/video.yaml) | [VideoTool](../server/src/agent_tools/video.rs) |
| [view_image](tools/view_image.yaml) | [ViewImage](../server/src/agent_tools/vision.rs) |
| [web_fetch](tools/web_fetch.yaml) | [WebFetchTool](../agent/src/tools/web_fetch.rs) |
| [web_search](tools/web_search.yaml) | [WebSearchTool](../agent/src/tools/web_search.rs) |
| [write](tools/write.yaml) | [FileWriteTool](../agent/src/tools/file_write.rs) |

## Editing and verification

- Change tool wording in YAML. Keep schema changes compatible with the handler's Rust argument type. The handler owns decoding, access checks, side effects and timeouts.
- To add a tool, add `tools/<name>.yaml`, bind its generated constant in `TypedTool::SPEC`, register the handler and add it to the corresponding `yaml_matches_tool_arguments` test. Update this index.
- Check argument compatibility with `cargo test --locked -p rushdino-agent -p rushdino-server --lib yaml_matches_tool_arguments`. Run `cargo test --locked -p rushdino-agent --lib -- engine::bootstrap tool_search tool_registry` for prompt assembly and discovery.
