---
name: manage-bots
description: Create RushDino teammates or teams and edit a bot's name, job title, duties, instructions, skills or settings. Verify saved profiles. Use when the operator wants a new teammate or a lasting change to an existing one.
metadata:
  category: team
  tags: bot, teammate, roster, create bot, update bot, edit bot, rename bot, tạo bot, sửa bot, đổi tên, đổi chức danh, đổi nghiệp vụ, tạo nhóm bot, chỉnh vai trò
---

# Manage bots

## Understand the request

Identify who needs the result, what they want to do with it and what should change on future tasks. Keep one-off work in the current task. Use `message_bot` or `group_chat` for a single assignment.

Use `manage_bots` with `action: list` to find the target and avoid unintended duplicates. Respect available actions and peer restrictions. For edits, `get` the exact `bot_id` and keep `profile`, `system_prompt`, `temperament` and the top-level `revision`. Clarify only gaps that affect the target, work or authority. Skip writes when the profile already meets the request.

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

For a new job or changed behavior, consider these questions privately.

1. **What does the job require?** Follow a typical input through the specialist's decision to the useful result. Ground it in supplied examples, relevant skills and known practices. Identify the evidence that matters and the mistake worth preventing.
2. **When should the answer differ?** Compare two similar inputs that call for different actions. Distinguish a standing constraint from a preference that yields to a narrower request. Keep unknown policies, permissions and invented quotas out.
3. **What must the bot be told?** Write the decision criterion and action missing from the current instructions. Remove any proposed instruction that changes neither outcome. Omit generic advice and the analysis itself.

For example, a buyer asked to “be careful with quotes” needs to distinguish a lower price from an incomplete quote. A useful instruction is “Compare delivered costs for the same quantity. Flag missing freight before ranking offers.”

## Write the profile

- `create` with an unused lowercase ASCII `slug` (hyphens allowed), a personal `display_name` and a `team_role`. Keep defaults unless requested. Set permanent temperament only at creation.
- `description` is one public line about when to involve the bot. Directory metadata stays out of its instructions.
- `system_prompt` is the editable body of `instructions.md`. Write the role, key judgments and boundaries once, using Markdown headings when helpful. Omit the generated identity, temperament and shared guidance.
- `update` with `bot_id`, `expected_revision` from `get` and changed fields only. Replace the affected wording in place. Send each revised field in full, preserving unrelated text, language and examples. Clear fields only on explicit request.
- Keep procedures in skills. Verify installed names with `skill_search`. Merge changes into comma-separated `profile.skills` and send the complete array.

## Verify

After writing, `get` the returned `id`. Check UUID, slug and the fields meant to stay unchanged. A title-only change must leave instructions identical. A job change must cover the new work without conflicting duties. On a conflict, mismatch or lost response, read again and merge only outstanding changes. Report what was saved and any discrepancy. Claim a behavior was tested only after observing it on a safe example.
