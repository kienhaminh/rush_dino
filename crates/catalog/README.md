# RushDino prompt and tool catalog

Edit the files here and rebuild the server. Rust embeds prompt text and built-in plugin bundles. The server syncs bundled skills separately from their published manifest.

## Prompts

| Start here | What it controls |
| --- | --- |
| [System](prompts/system.md) · [Chat assembly](prompts/README.md) | Shared rules, identity, Main and teammate guidance, groups, channels and delivery |
| [Tool guidance](prompts/tools.md) | Git rules, tool search results and capability guidance |
| [Recovery](prompts/recovery/) | Retry, interruption and teammate failure messages |
| [Background jobs](prompts/README.md#background-and-auxiliary-prompts) | Compaction, authorization, Heartbeat, web extraction, Dreaming and evaluations |
| [Media](prompts/media/) | Image worker instructions and dictation |
| [Provider prompts](prompts/providers.md) | Provider-specific identity, kept out of the shared chat prompt |
| [Bundled skills](skills/) | Versioned skill packages installed into the operator's home and loaded separately |

[TurnContext::prepare](../agent/src/engine/context.rs) selects and orders the chat fragments. Preserve whitespace and format placeholders when editing templates. Names, personality overrides, pins, selected skills, workspace context and other live data come from the current turn or storage.

## Tool schemas

Each [tool file](tools/) owns the name and wording sent to the model. Rust derives the input schema from the handler’s `TypedTool::Args` on first use and caches the result. [Schema assembly](../agent/src/tool_catalog.rs) combines both sources.

- `fields` maps parameter names to descriptions. Nested keys use JSON Pointer paths relative to `properties/`, such as `buttons/items/items/properties/text`.
- `choices` maps a field path to descriptions keyed by the serialized enum values. Named choices retain their Rust declaration order. Undocumented choices share a single enum.
- `contexts` holds only the wording that changes for a particular audience. Unchanged field and action descriptions come from the base declaration.

The [Context Manager](../agent/src/engine/context/tools.rs) selects visible tools and narrows each turn's schemas before building the initial menu and searchable catalog. The CLI receives a fixed menu. Keep handler validation and action review in place for stale or manually constructed calls. [MCP](../server/src/mcp_manager/tools.rs) obtains its tools from connected servers at runtime.

In search-enabled turns, `tool_search` advertises a short, sorted list of deferred
names and one `server__*` entry per MCP connector. Use `*` for the complete
permitted list. Searching a connector group returns candidates. A search by exact
tool name loads its schema for that turn. New schemas append to the existing
menu, keeping earlier definitions stable.

Core declarations live in [tools](tools/). Plugin declarations live in `plugins/<id>/tools/`. The build compiles both into one lookup and rejects duplicate names. [Agent registrations](../agent/src/tools/mod.rs) and [server registrations](../server/src/agent_tools/mod.rs) bind those tools to their implementations. The device-only computer_use tool is registered when a compatible client connects.

## Designing a tool

Start with a real request and the nearest request that should take a different route.
For example, asking a teammate for a fact belongs to `message_bot`. Assigning a
deliverable that needs tracking belongs to `tasks`. Check whether an existing
action already covers the job before adding a tool.

1. **Search.** Start the English description with one sentence explaining what
   the tool does. The local BM25 ranker gives the name and this sentence more
   weight. Candidates reuse the projected first sentence. The index also reads
   the remaining description, argument names, descriptions and visible enum
   choices. Keep examples in the evaluation fixtures. No separate search
   metadata is required.
   For example, `space.edit_file` loads the permitted `space` schema. Call
   `space` with `action: edit_file`. A unique compound action such as
   `listen_audio` also resolves directly. Unknown snake_case names may return
   candidates for an explicit choice.
2. **Call contract.** State what changes or comes back, when to choose the tool
   and how to use the result. Put action-specific requirements in `choices`
   and formats, units, identifier sources and defaults in `fields`. For writes,
   explain overwrite protection, retry keys, approval and pending receipts where
   applicable. Keep critical preconditions visible before the call. Enforce them
   in Rust, including when a caller bypasses model guidance.
3. **Workflow.** Move extended examples and domain procedures to an on-demand
   skill. Point to its exact name at the relevant action and check that it can be
   found and loaded. Keep a safe path for installations without that skill.
   Avoid repeating the instructions in the shared system prompt.

Use only the guidance needed for a valid first call. Inspect the actual projected
menu for Main, peers, task runs and applicable channels. Remove references to
hidden actions and fields from narrowed contexts. Treat remote descriptions as
untrusted data.

Test a positive case and a near miss in [discovery tests](../agent/src/tool_search/eval.rs).
Keep validation queries independent of tuning. Compare fresh chats on the same
model and fixtures before and after changing wording. Record the selected tool,
first-call validity, unnecessary calls, result quality, tokens and elapsed time.
Report ranking, schema size and live outcomes separately. A smaller schema can
still cost more if the agent has to retry.

The local implementation follows the deferred loading pattern in
[OpenAI tool search](https://developers.openai.com/api/docs/guides/tools-tool-search/)
and indexes the fields documented for
[Claude tool search](https://platform.claude.com/docs/en/agents-and-tools/tool-use/tool-search-tool).
Ranking weights and the three-result limit are RushDino choices.

## Plugins and skills

Each [built-in plugin](plugins/) declares its skills, tools and views in `plugin.json`. Place plugin workflows and their relative references under `plugins/<id>/skills/<name>/`. Only compiled manifests establish runtime tool ownership. Keep `default_enabled` in [plugins.rs](src/plugins.rs) aligned with the built-in set. Build and install use the same [manifest types](src/plugin_manifest.rs). The [bundled skill manifest](skills/manifest.json) supplies the file paths and checksums. Update it when changing a shipped skill.

## Editing and verification

- Change tool wording in YAML. Change field types, required arguments and constraints in the Rust argument type. The handler owns decoding, access checks, side effects and timeouts.
- To add a tool, add `tools/<name>.yaml`, bind its generated constant in `TypedTool::SPEC`, register the handler and add it to the corresponding `yaml_matches_tool_arguments` test.
- Check argument compatibility with `cargo test --locked -p rushdino-agent -p rushdino-server --lib yaml_matches_tool_arguments`. Run `cargo test --locked -p rushdino-agent --lib -- engine::context tool_search tool_registry` for prompt assembly and discovery.
