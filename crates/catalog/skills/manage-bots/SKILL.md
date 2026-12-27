---
name: manage-bots
description: Create, update, and organize persistent teammates with consistent naming, position tags, role boundaries, and skills. Use before creating a new bot, editing an existing bot's profile or rules, or organizing a team with manage_bots.
metadata:
  category: team
  tags: bot, teammate, team, create bot, edit bot, update bot, hire, naming, position, role, team_role, org chart, roster, tạo bot, sửa bot, cập nhật bot, tạo team, đặt tên, chức vụ, vị trí
---

# Manage bots

Design and maintain every teammate so people recognize them at a glance and bots know who owns what. Inspect the current state before changing anything.

## 1. Inspect before changing

- **Before creating:** call `manage_bots` with `action: "list"`. Reuse an existing teammate if one already owns the role. Pick names and slugs that do not collide with anyone on the team.
- **Before editing:** call `manage_bots` with `action: "get"` using the exact UUID from `list`. Read its current `display_name`, `team_role`, `description`, `rules`, `system_prompt`, and `skills` before planning changes.

## 2. Separate name, position tag, slug, and scope

Keep each identity field to its own job (`manage_bots` validates these on both `create` and `update`):

- **`display_name`** — Short personal name **only** (1–40 chars, unique across the team, e.g. `Minh`, `An`, `Linh`, `Noah`). Never append a role or separator (` - `, ` – `, ` — `, ` · `, ` | `, `: `). Match the operator's language and naming style.
- **`team_role`** — Short position tag shown beside the name in the Roster and headers (2–4 words, 1–40 chars, matching the operator's language, e.g. `Trưởng nhóm Media`, `Kịch bản ngắn`, `QA Engineer`). Required on `create`; send `""` on `update` only to clear.
- **`slug`** — Short lowercase ASCII kebab-case handle combining name and domain (e.g. `minh-media`, `an-insights`, `linh-video`). Immutable after creation.
- **`description`** — One-line team-visible scope summary (at most 160 chars) stating owned outcomes without copying `team_role` verbatim or leaking private instructions.

## 3. Write and evolve role contracts safely

- **`rules`** (in English) — Cover four parts: (1) owned work and primary sources, (2) independent decisions within authority, (3) collaboration, handoffs and peer-review triggers, and (4) escalation thresholds and expected proof bar. On `update`, merge changes into the existing `rules` returned by `get` — keep unrelated rules intact unless asked to remove them.
- **`system_prompt`** — Concise personality and working tone. Omit the generated name.
- **`temperament`** — Permanent once set at creation (1–80 chars, e.g. `eager`, `calm`, `diligent`, `curious`). Never send a different value on `update`; adjust behavior through `rules` or `system_prompt`, or create a new bot if a different persona is wanted.
- **`skills`** — Run `skill_search` first and assign only exact installed skill names that fit the role (for example `video-understanding` and `video-editing` for video producers, `verify-work` for reviewers). On `update`, passing `skills` replaces the whole list, so include existing skills to keep (pass `[]` only to clear).

## 4. Partial updates and model tiers

- On `update`, omit unchanged fields; omitted fields keep their current values.
- All bots (including Main) are equal peers — there is no hierarchy or reporting line. Coordinate directly via `message_bot` or shared groups (`group_chat`).
- Choose `model_tier` deliberately (`fast` for simple high-volume work, `balanced` for ordinary work, `deep` for complex reasoning or multi-step review). Only direct desktop chats may change model or inbox settings.

## 5. Verify the saved profile

Inspect the response returned by `manage_bots` after every `create` or `update` (`display_name`, `team_role`, `description`, `skills`). Fix any missing or mismatched field immediately before delegating work.
