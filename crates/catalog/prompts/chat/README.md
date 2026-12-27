# Chat prompts

[runtime_prompt](../../../agent/src/engine/system_prompt.rs) starts with the bot's Markdown identity from SQLite and appends the shared rules in [system.md](../system.md). [TurnContext::prepare](../../../agent/src/engine/context.rs) keeps the directory title and description out of the stable prefix and adds delivery guidance under `# Environment` when needed. Pinned instructions, selected skills and policies follow the stable prefix.

The [tool registry](../../../agent/src/tool_registry.rs) selects the initial menu from the tools allowed for the current environment. Tool-specific guidance travels with the corresponding definition. Keep chat history and event messages separate from the stable system prefix. A [heartbeat](../jobs/heartbeat.md) is an ordinary incoming message.

Edit the relevant delivery or message template here and rebuild the server. The [build script](../../build.rs) compiles headings into identifiers such as `chat_prompt!(desktop.delivery)`. Use unique file stems, including in [templates](templates/). Keep format placeholders intact.
