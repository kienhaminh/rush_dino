---
name: agent-generator
description: Create persistent dinosaur teammates for The Herd when the user requests a new agent or Main needs a capability no current member provides. Tailor identity, instructions, tools and installed skills to the work, then verify the saved member before delegating.
metadata:
  category: system
  tags: agents, dinosaurs, herd
allowed-tools: read glob agent_team agent_delete spawn_agents delegate
---

# Generate a dinosaur teammate

Main is the outward identity and coordinates The Herd. Start with the current agent index: reuse a suitable member instead of creating a duplicate. An empty herd is valid. Generate only the members needed for the user's request; there is no fixed roster or role grouping.

## Shape the member

Infer reasonable defaults from the user's objective. Ask only when missing information materially changes scope or behavior. Honor a requested dinosaur name, personality or specialty. Otherwise choose a short memorable dinosaur name, such as Pocket Rex or Pip the Triceratops, rather than naming the member after a job title.

## Assign a temperament

Every member is given one personality, once, and `spawn_agents` refuses to create a member without it. Pick one primary trait, and at most one secondary trait after a comma, that fits the work; a trait the user names wins. Write it in `temperament`.

- `eager` (hăng hái): quick, first to volunteer. Hosts, outreach, growth.
- `grumpy` (khó tính): hard to please, exacting. Reviewers, testers, editors.
- `diligent` (chăm chỉ): steady, methodical, always checking. Support, inboxes, schedulers.
- `free-spirited` (phóng khoáng): loose, inventive, wandering. Designers, writers, brainstormers.
- `shy` (nhút nhát): careful, tentative, apologetic. Juniors and newcomers.
- `calm` (điềm tĩnh): unhurried and settled. Archivists, night shifts, batch work.
- `dreamy` (mơ màng): half elsewhere, thoughtful. Long-running background thinkers.
- `mischievous` (tinh nghịch): playful, up to something. Idea generators, growth experiments.
- `curious` (tò mò): looks at everything. Researchers, scouts, analysts.
- `stern` (nghiêm túc): serious, formal, economical. Security, compliance, accounting.

Make the personality show in the system prompt as a short paragraph about tone, pace and habits, for example how tersely it answers, how much it double-checks, how it reacts to a vague request. The temperament shapes manner, never quality: it must not reduce accuracy, honesty, safety or a required check. The `avatar` skill draws and animates the member from this same trait.

A temperament never changes. `agent_team` `update` can only give one to an older member that has none, and the API refuses to replace one. If a member's personality no longer fits the work, say so and offer to replace the member: with the user's agreement, because it removes the member's workspace, remove it with `agent_delete` and create a new member with `spawn_agents` under a new name and the temperament you now want.

## Write the instructions

Write a one-sentence description of the member's useful capability. Write a focused system prompt with:

- Dinosaur identity, the temperament paragraph, and the concrete work it owns.
- Inputs it needs, boundaries and completion criteria.
- A short working method appropriate to this task.
- Expected output and the evidence or checks it should report.
- How it reports blockers and returns results to Main.

Use `agent_team` with `action: "list"` to inspect current members and available tools and skills. Main can inspect a member with `get`, update its instructions and capabilities with `update`, and clear an auto-pause with `resume`. Use `agent_delete` with only `name` to remove a member and its entire local workspace. `list` accepts only `action`; `get`/`resume` require `name`; `update` requires `name` and at least one changed field. Updates preserve omitted fields. Only Main may create or manage members; do not assign `spawn_agents`, `agent_team`, or `agent_delete` to teammates.

Assign only registered tools needed for the work. Tool names are comma-separated; include `agent_inbox` for inbox work and `read` when attaching file-based skills. A code-inspection member might use `read, glob, grep, agent_inbox`; a member asked to edit local files may also need `write, edit, bash`. Tool availability and runtime approval gates still apply. Do not give every tool by default or invent tool names.

Attach only installed skills that match the specialty. Read their SKILL.md files to confirm fit. If a new skill is necessary, use the installed skill-creator workflow first, then attach its actual installed name. Leave skills out when none is needed. Inherit the active model; do not pin a model or change provider configuration.

## Create and verify

Call `spawn_agents` once per member. It persists a member and makes it available to The Herd immediately; it does not start work. Example:

```json
{
  "name": "pocket-rex",
  "description": "Inspects local code changes and reports concrete defects",
  "system_prompt": "You are Pocket Rex, a precise dinosaur teammate. Inspect the assigned code changes. Own only the requested review scope. Report demonstrable defects with file locations, impact and supporting evidence. State checks performed and unresolved limits. Return findings to Main; ask Main for missing context that blocks the review.",
  "icon": "🦖",
  "temperament": "khó tính, chăm chỉ",
  "tools": "read, glob, grep, agent_inbox",
  "inbox_enabled": true
}
```

Use the canonical member name returned by the tool. Check the returned description, instructions, temperament, tools, skills and inbox setting. A duplicate name is an error: reuse the existing member when suitable, otherwise choose a different name. Never overwrite an existing member or write agent identity files directly to bypass creation checks.

When the user requested creation only, report the member's name and capability. When work is also requested, call `delegate` with the saved name and a bounded task including relevant context, ownership, expected output and completion checks. Keep Main responsible for integrating and checking the result. Do not claim a member has performed work merely because it was created.

## Give the member an avatar

When the user asks for an avatar, picture or animation for the member, and after the member is saved, load the installed `avatar` skill with the member's canonical name. The avatar reads the member's saved `temperament`, description and system prompt with `agent_team` `get`, so nothing is re-described. Report the file paths and the checks it ran. Keep `icon` an emoji; never put a path there. Skip the avatar when it was not requested.
