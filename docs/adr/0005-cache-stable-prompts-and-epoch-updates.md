# Prompts are layered for caching and improvements apply in epochs

Status: accepted; amended: a conversation takes up a change at its next message

Automatic memory and skill updates would otherwise invalidate the prompt cache on every change. The system prompt is ordered by change rate (static persona/safety/tooling → slow skill, agent, and playbook indexes → fast memory and user preferences) with a cache breakpoint after each layer. Improvements are collected into a snapshot and loaded only at boundaries (new session or run, compaction, or a scheduled window); a running run keeps its snapshot to the end. Volatile memory is retrieved through `memory_search` rather than embedded, leaving only a stable preference summary in the prompt.

This deliberately stops filtering the skill index per user input (`resolve_skills_for_prompt`), which changes the prefix between turns; the full index is stable and cacheable.

## Consequences

- The Anthropic provider must set explicit `cache_control` breakpoints; cache hit rate is tracked per agent to catch layers that break caching.

## Amendment: the next message is the boundary

Boundaries were new sessions and runs, compaction, and a scheduled window, and a conversation that had changes waiting showed a notice with an "Apply changes now" button. Nobody should have to decide that. A conversation now crosses a boundary at its next message after something in its prompt changed: a skill, an agent definition, a persona file, `USER.md`, the tool set, pinned documents or learning guidance. A request already running keeps the Epoch it started with, and a message after which nothing changed sends a byte-identical prompt under the same Epoch, so the cache is lost only when the prompt really changed.

A change costs one cold request: the provider caches by prefix and the system prompt comes before the history, so any change to it, even in L3, writes the system prompt and the whole history to the cache again. Nothing in the layers moves per turn (L1 is the agent prompt and tools, L2 the skill and agent indexes, L3 `USER.md`; volatile memory is read through `memory_search`), so that happens only when the prompt really changed.

Changes the conversation's own agent made during its last turn, such as a `USER.md` write or a new skill, are held back while the cache is warm (`prompt.cache_ttl_secs`, 300 by default, counted from the end of that turn): the agent saw them happen in its tool results and does not need a new prompt to know them. The next message takes them up once the cache is cold or the history was compacted, and together with any change made elsewhere in the meantime. A change to the agents or the tools is never held back, since delegation and tool calls go by the Epoch's lists. What was settled lives in memory only, so a restart or a Settings change applies earlier, never later.

The scheduled window, `prompt.epoch_window`, and `POST /api/conversations/:id/epoch/refresh` are gone, and so are the notice and the button; the setting in an old `config.toml` is ignored. `pendingChanges` on a conversation stays and now means "the next message sends a new prompt".
