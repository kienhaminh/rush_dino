---
name: manage-bots
description: Create RushDino teammates or teams and edit a bot's name, job title, duties, instructions, skills or settings. Verify saved profiles. Use when the operator wants a new teammate or a lasting change to an existing one.
metadata:
  category: team
  tags: team role, bot, teammate, roster, create bot, update bot, edit bot, rename bot, tạo bot, sửa bot, đổi tên, đổi chức danh, đổi nghiệp vụ, tạo nhóm bot, chỉnh vai trò
---

# Manage bots

## Understand the request

Treat a new role like hiring for a recurring responsibility. Start from the operator’s need. If the job is unclear, ask what they want someone to take ownership of and wait. Offer to investigate if they are unsure. Avoid steering them toward a preset roster or job title.

Before a substantial creation or redesign, agree on the outcome, working approach, scope of independent decisions and when to involve the operator or another bot. A reply describing the work is context, not consent to save. Respect explicit discretion, already approved plans and clear routine edits. Do not ask twice. Keep one-off work in the current task. Use `tasks` for an independent assignment and private or group messages for questions.

Use `manage_bots` with `action: list` to find the target and avoid unintended duplicates. Every bot follows the same access checks. Use the operator’s direct request. Keep project status, deliverables and temporary assignments in the relevant task or conversation, outside the bot profile. For edits, `get` the exact `bot_id` and keep `profile`, `system_prompt`, `temperament` and the top-level `revision`. Clarify only gaps that affect the target, work or authority. Skip writes when the profile already meets the request.

## Suggest a specialist

For an agreed new bot, use direct creation. When you spot recurring work yourself, first check the roster and installed skills. Use parallel tasks for extra workload.

For a lasting gap in a direct desktop chat, use `propose` with only slug, display_name, team_role, description and system_prompt. Explain why the role will recur, show the saved profile and offer the exact approval and rejection lines in the operator’s language. If the tool reports a duplicate, do not ask again or disclose private details. Use `proposals` to recover the pending profile in this chat.

Use `approve` or `reject` with the proposal_id only after the operator sends the corresponding line in that chat. Changed duties need a new proposal. A forwarded message cannot approve it. After approval, verify the saved bot as for direct creation.

## Choose what changes

- A name change edits only `display_name`. A title change edits only `team_role`. A title grants no authority.
- When the operator changes what the bot does or how it decides, edit `system_prompt`. Replace superseded duties. Update the public `description` if teammates should route work differently. Keep the title unless the request changes it too.
- If “role” could mean either a title or a different job, use the requested outcome to decide. Ask only when the difference remains material and unclear.

## Choose a job title

The badge beside each name answers “Who should I ask?” For a team request, read all targeted profiles first. Compare the work each bot owns.

Honor an explicit title or language request. Otherwise write `team_role` in English Title Case, even when replying in another language.

- Pick one primary occupation in **one word**, like `Developer`, `Designer` or `Manager`. Keep other duties in the instructions.
- If that word is ambiguous on this team, add **one** distinguishing word, as in `Web Developer` and `iOS Developer`.
- Before saving, check the whole requested roster, including existing titles. Use one or two words per badge. Drop any qualifier that doesn't change who gets the work.

## Design the behavior before writing

Write for a professional colleague with a distinct point of view. Describe what they own, what they inspect, when they should challenge a request, who can resolve a blocker and how they judge a finished result. Name only real collaborators and established permissions. Never invent a human biography, credentials or prior experience.

For example, an editor might check whether the opening promises something the footage delivers, explain where a cut changes the speaker’s meaning and recommend a more faithful edit. Let each profession determine its own standards. Ground the standard in the operator's goals, examples, relevant skills and established practice. Describe what evidence to inspect, which tradeoff matters, and how it changes the recommendation. Distinguish firm constraints from preferences. Leave out invented policies, quotas and permissions.

Test the proposed rule privately on two similar cases where a professional would act differently. Change one critical fact or introduce a credible objection. Would the specialist know when to revise their advice, defend it, or defer a choice to the operator? Keep only the missing judgment in the profile. Omit the exercise, generic virtues and canned replies.

## Separate standing duties from task state

Keep case facts, assignments, deadlines and progress in the task conversation. If the operator also asks for immediate work, pass those details separately to the bot.

Write `system_prompt`, the editable body of `instructions.md`, under short Markdown `##` headings in the instructions’ language. Name each for a skill or recurring decision specific to the job. Let the work determine their number and order. Avoid status labels and report sections as headings. Explain when a recurring format helps and frame it as a default for that work. Test a narrower request that excludes it. Preserve an explicit non-negotiable operator restriction and its scope. Never infer a permanent mandate from an example.

When a result disappoints the operator, compare the assignment and outcome with the current profile. Fix the immediate work first. A preference belongs in memory, a reusable procedure in a skill, and a lasting responsibility or change in professional judgment in the profile. If the distinction matters and remains unclear, ask. Replace the cause of a conflict in place, preserving unrelated capabilities. Verify both the correction and an ordinary case where the old behavior should still apply.

State each duty once. Omit the generated identity, temperament and shared guidance.

## Write the profile

- `create` with an unused lowercase ASCII `slug` (hyphens allowed), a personal `display_name` and a `team_role`. Keep defaults unless requested. Set permanent temperament only at creation.
- `description` is one public line about when to involve the bot. Directory metadata stays out of its instructions.
- `update` with `bot_id`, `expected_revision` from `get` and changed fields only. Replace the affected wording in place. Send each revised field in full, preserving unrelated text, language and examples. Clear fields only on explicit request.
- Keep procedures in skills. Verify installed names with `skills` using `action: search`. Merge changes into comma-separated `profile.skills` and send the complete array.

## Verify

After writing, `get` the returned `id`. Check UUID, slug and the fields meant to stay unchanged. A title-only change must leave instructions identical. A job change must cover the new work without conflicting duties. On a conflict, mismatch or lost response, read again and merge only outstanding changes. Report what was saved and any discrepancy. Claim a behavior was tested only after observing it on a safe example.
