# Run-scoped skills and live discovery

Status: accepted.

## Decision

Skill selection is structured run input. The composer sends skill names, and
admission validates enabled installed skills before accepting work. Each run
retains the exact loaded `SKILL.md` instructions, source path and SHA-256 hash in
SQLite. Main and Project execution use that snapshot even if the file changes
while queued. Selection does not permanently change the conversation prompt.
The public run record exposes provenance without duplicating instruction bodies.

Agents discover skills through a live name/description search and explicitly
load relevant instructions. Search and load read installed files rather than a
catalog frozen in the conversation Epoch. Search uses lexical matching without a graph service or separate
model-backed ranker. Loaded results remain in the run's tool trace; a later
explicit load can obtain a newer version. Resource files referenced by a skill
are read through existing scoped file tools and are not frozen with `SKILL.md`.

Skill selection and loading never register or authorize tools. Existing disabled
skills, disabled tools, agent allowlists and Project scope remain authoritative.
Requests have bounded skill counts and file sizes. Malformed, missing or disabled
selected skills fail admission with a clear error rather than silently dropping
the user's selection.

## Epoch compatibility

An existing Main Epoch refreshes once before its next turn to gain discovery
guidance. The previous Epoch and transcript remain available; an already running
turn keeps its prompt. Sessions without skill discovery tools retain the static
index fallback. The bundled Workflow orchestration guidance stays preloaded.

Experiments retain their frozen skill subsets and static skill index. Trials
cannot call live `skill_search` or `skill_load`, which would bypass the Variant
subset and read the mutable live home.
