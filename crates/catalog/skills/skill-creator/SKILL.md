---
name: skill-creator
description: Create, update, or test a reusable Agent Skill (`SKILL.md` and optional `references/`). Use when asked to turn a repeated workflow into a skill or improve an existing skill.
metadata:
  category: team
  tags: skill, SKILL.md, create skill, update skill, workflow, playbook, tạo skill, sửa skill
---

# Create or update a skill

Keep skills lean, portable, and grounded in steps a bot can actually execute.

## Structure

Each skill lives in its own folder under `~/.rushdino/skills/<name>/`:

- `SKILL.md` (required) — YAML frontmatter plus concise, imperative instructions.
- `references/` (optional) — deeper checklists, examples, or schemas loaded only when needed.

## Author `SKILL.md`

1. **Frontmatter:**
   - `name`: lowercase ASCII kebab-case matching the folder name (1–64 chars).
   - `description`: one or two sentences stating *what* the skill does and *when* to trigger it. Include natural keywords in the operator's language.
   - `metadata` (optional): `category` and comma-separated `tags` for search.
2. **Progressive disclosure:** keep `SKILL.md` short (~30–60 lines) and focused on the decision flow and main steps. Move lengthy edge cases, tables, or templates into `references/<topic>.md` and point to them explicitly from `SKILL.md`.
3. **Actionable steps:** name the exact tools, inputs, and verification checks. Avoid repeating rules that already live in the system prompt or tool descriptions. Do not hardcode secrets, personal paths, or one-off IDs.

## Test before finishing

1. Save the skill cleanly (do not overwrite built-in or plugin-managed skills; create a user skill instead).
2. Call `skills` with `action: search` and a realistic `query` and confirm the skill surfaces near the top.
3. Call `skills` with `action: load` and the exact skill `name` and verify the frontmatter parses cleanly, instructions read clearly, and any referenced files exist and are readable.
