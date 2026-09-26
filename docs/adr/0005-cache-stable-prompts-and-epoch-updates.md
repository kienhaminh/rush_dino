# Prompts are layered for caching and improvements apply in epochs

Status: accepted

Automatic memory and skill updates would otherwise invalidate the prompt cache on every change. The system prompt is ordered by change rate (static persona/safety/tooling → slow skill, agent, and playbook indexes → fast memory and user preferences) with a cache breakpoint after each layer. Improvements are collected into a snapshot and loaded only at boundaries (new session or run, compaction, or a scheduled window); a running run keeps its snapshot to the end. Volatile memory is retrieved through `memory_search` rather than embedded, leaving only a stable preference summary in the prompt.

This deliberately stops filtering the skill index per user input (`resolve_skills_for_prompt`), which changes the prefix between turns; the full index is stable and cacheable.

## Consequences

- The Anthropic provider must set explicit `cache_control` breakpoints; cache hit rate is tracked per agent to catch layers that break caching.
