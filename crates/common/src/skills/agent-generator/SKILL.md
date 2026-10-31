---
name: agent-generator
description: Create persistent dinosaur teammates for The Herd only when the user explicitly requests a new agent definition. Tailor identity, instructions, tools and installed skills to the work, then verify the saved member before delegating.
metadata:
  category: system
  tags: agents, dinosaurs, herd
allowed-tools: read glob agent_team agent_delete spawn_agents delegate
---

# Generate a dinosaur teammate

Main is the outward identity and coordinates the shared team. Agent definitions are global; Project and task sessions provide isolation. A new workspace starts with six members: Rex (Project management), Triceratops (review), Stego (research), Bronto (planning), Parasaur (writing), and Ankylo (code). Read the live team before choosing an agent; older workspaces can differ.

Creating a Project or receiving a task must not create another agent definition. Dispatch Project work with `project` action `dispatch`; use existing agents for execution. Create a definition only when the user explicitly requests a lasting team change. PMs may inspect and reuse the team, but cannot create, update or delete shared definitions.

## Shape the member

Infer reasonable defaults from the user's objective. Ask only when missing information materially changes scope or behavior. Honor a requested dinosaur name, personality or specialty. For an authorized new definition, choose a short memorable dinosaur name, such as Pocket Rex or Pip the Triceratops, rather than naming the member after a job title.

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

Use `agent_team` with `action: "list"` to inspect current members and available tools and skills. Main can inspect a member with `get`, update its instructions and capabilities with `update`, and clear an auto-pause with `resume`. Use `agent_delete` with only `name` to remove a member and its entire local workspace. `list` accepts only `action`; `get`/`resume` require `name`; `update` requires `name` and at least one changed field. Updates preserve omitted fields. Only Main may create or change shared definitions for an explicit user team-management request. PMs may use `agent_team` to list and inspect shared agents. Do not grant `spawn_agents` or `agent_delete` to teammates.

Assign only the basic tools the work needs: `read`, `write`, `edit`, `glob`, `grep`, `bash`, `web_search`, `web_fetch`, comma-separated. Every member gets `bash`, `read` and the skill tools anyway, and reaches RushDino (its inbox, Main, memory, history, a Library) through the `rushdino` CLI in `bash`; other tool names are dropped while `agent.tool_scope` is `basic`. A code-inspection member might use `read, glob, grep, bash`; a member asked to edit local files may also need `write, edit`. Do not invent tool names.

Attach only installed skills that match the specialty. Read their SKILL.md files to confirm fit. If a new skill is necessary, use the installed skill-creator workflow first, then attach its actual installed name. Leave skills out when none is needed. Do not change provider configuration.

## Choose a model tier

Set `model_tier` for every member from the work it owns, not from its temperament. The tier is resolved to a concrete model of the provider profile that is active when the member runs, so it stays right when the model or the provider changes. Call `agent_team` `list` first: its `model_tiers` shows what each tier means on this machine now.

- `balanced`: the usual choice for ordinary work such as summaries, edits, searches and coordination.
- `fast`: simple or high-volume work where speed and cost matter more than depth, such as classification, formatting or polling.
- `deep`: deep reasoning or complex coding, long chains of dependent decisions, or hard debugging. It is the costliest tier, so use it only when the work needs it.

Pin an exact model name only when the user names one, with `agent_team` `update` and `model`; it is checked against the active provider and wins over the tier. Tell the user which model the tier resolved to (the returned `model_choice`) and how it is billed: per token on an API key, against the plan's quota on a sign-in. Never quote a dollar figure for a sign-in profile. The tier can change later with `agent_team` `update` and `model_tier` (`null` inherits the chat model). To justify a change, run a Trial whose Variants differ only in model and let the user decide; do not escalate a tier on your own.

## Create and verify

Call `spawn_agents` once per member. It persists a member and makes it available to The Herd immediately; it does not start work. Example:

```json
{
  "name": "pocket-rex",
  "description": "Inspects local code changes and reports concrete defects",
  "system_prompt": "You are Pocket Rex, a precise dinosaur teammate. Inspect the assigned code changes. Own only the requested review scope. Report demonstrable defects with file locations, impact and supporting evidence. State checks performed and unresolved limits. Return findings to Main; ask Main for missing context that blocks the review.",
  "icon": "🦖",
  "temperament": "khó tính, chăm chỉ",
  "model_tier": "balanced",
  "tools": "read, glob, grep, bash",
  "inbox_enabled": true
}
```

Use the canonical member name returned by the tool. Check the returned description, instructions, temperament, model tier, tools, skills and inbox setting. A duplicate name is an error: reuse the existing member when suitable, otherwise choose a different name. Never overwrite an existing member or write agent identity files directly to bypass creation checks.

When the user requested creation only, report the member's name and capability. When work is also requested, call `delegate` with the saved name and a bounded task including relevant context, ownership, expected output and completion checks. Keep Main responsible for integrating and checking the result. Do not claim a member has performed work merely because it was created.

## Give the member an avatar

When the user asks for an avatar, picture or animation for the member, and after the member is saved, load the installed `avatar` skill with the member's canonical name. The avatar reads the member's saved `temperament`, description and system prompt with `agent_team` `get`, so nothing is re-described. Report the file paths and the checks it ran. Keep `icon` an emoji; never put a path there. Skip the avatar when it was not requested.
