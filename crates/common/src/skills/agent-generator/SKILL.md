---
name: agent-generator
description: Creates or edits persistent dinosaur teammates only when the user explicitly requests a lasting team change. Tailors identity, Bot contract (owns, anti-jobs, oversight, proof), tools and installed skills, then verifies the saved definition.
metadata:
  category: system
  tags: agents, dinosaurs, team
allowed-tools: read glob bash message_agent
---

# Generate a dinosaur teammate

Main coordinates the team. Agent definitions belong to the whole install. A new install has Main alone; inspect the live team with `rushdino agent list --json` rather than assuming any teammate is installed.

Use `team-coordination` to hand work to existing teammates. Receiving a task does not authorize creating a definition; create one only for an explicit lasting team change. `run.start` starts a Main turn in a user conversation, not a teammate assignment.

## When to split a new teammate (anti-generalist rule)

Never create vague "general helper" or "assistant" definitions. Create a separate teammate only when the recurring work clearly differs along at least one axis:

1. **Goal & deliverables** (`owns` / definition of done)
2. **Tools or workspace scope**
3. **Working style / temperament**
4. **Oversight boundary** (`hand_over`, `review`, `approve`)
5. **Schedule or recurring loop**

## Run the 4-question Bot contract audit

Before saving any teammate, answer all four questions:

1. **What does it own (`--owns`)?** Concrete deliverables and definition of done.
2. **What tools does it need (`--tools`)?** Least privilege from `read`, `write`, `edit`, `glob`, `grep`, `bash`, `web_search`, `web_fetch`.
3. **What must it never do without approval (`--anti-jobs`)?** Explicit boundaries (e.g., never merge/push main, never send external messages, never invent unseen metrics).
4. **Where does it stop (`--oversight` & `--proof`)?**
   - `hand_over`: routine read-only, gathering, or bounded internal checks.
   - `review` (safe default for new teammates): drafts, proposals, or PR prep for review before external effect.
   - `approve`: high-blast-radius changes, spending, access, or deleting.
   - `--proof`: concrete evidence required before reporting completion (file paths, diffs, command outputs, quoted sources with URLs).

## Shape the member

Infer reasonable defaults from the user's objective. Ask only when missing information materially changes scope or behavior. Honor a requested dinosaur name, personality or specialty. For an authorized new definition, choose a short memorable dinosaur name, such as Pocket Rex or Pip the Triceratops, rather than naming the member after a job title.

## Assign a temperament

Every member is given one personality, once. Pick one primary trait, and at most one secondary trait after a comma, that fits the work; a trait the user names wins. Pass it as `--temperament`.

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

Make the personality show in the system prompt as a short paragraph about tone, pace and habits, for example how tersely it answers, how much it double-checks, how it reacts to a vague request. The temperament shapes manner, never quality: it must not reduce accuracy, honesty, safety or a required check.

A temperament never changes. Saving a member again can only give one to an older member that has none, and the API refuses to replace one. If a member's personality no longer fits the work, say so and offer to replace the member: with the user's agreement, because it removes the member's workspace, remove it with `rushdino agent delete <name>` and create a new member under a new name with the temperament you now want.

## Write the instructions

Write a one-sentence description of the member's useful capability. Write a focused system prompt with:

- Dinosaur identity, the temperament paragraph, and a concise working method.
- How it checks its work, escalates blockers, and returns results to Main.
- Keep structured contract fields in `--owns`, `--anti-jobs`, `--oversight`, and `--proof` so they appear consistently in Main's roster and the teammate's frozen Epoch.

Run `rushdino agent get <name> --json` to read a member's tools, skills and temperament. `rushdino agent create --name <name> ...` without `--new` saves an edited definition; pass every field you mean to keep. `rushdino agent delete <name>` removes a member and its entire local workspace. The operator clears an auto-pause in the app. Only Main may create or change shared definitions, for an explicit user team-management request; other sessions may list and inspect them.

Assign only the basic tools the work needs: `read`, `write`, `edit`, `glob`, `grep`, `bash`, `web_search`, `web_fetch`, comma-separated. Every member gets `bash`, `read` and the skill tools anyway, and reaches RushDino (its inbox, Main, Memory, conversation search and images) through the `rushdino` CLI in `bash`; other tool names are dropped. Do not invent tool names.

Attach only installed skills that match the specialty. Use `skill_search` and `skill_load` to confirm fit. Leave skills out when none is needed. Do not change provider configuration.

## Create and verify

Run `rushdino agent create --new` once per member. It persists a member and makes it available to the team immediately; it does not start work. Example:

```bash
rushdino agent create --new --name pocket-rex \
  --description "Inspects local code changes and reports concrete defects" \
  --owns "Code diff reviews and concrete defect reports with reproduction steps" \
  --anti-jobs "Never merge branches, push commits, or alter unrelated files without approval" \
  --oversight review \
  --proof "File paths, line numbers, failing check output, and diff snippets" \
  --prompt "You are Pocket Rex, a precise dinosaur teammate. Inspect assigned changes methodically, verify every claim against actual files and tests, and escalate blockers immediately." \
  --icon 🦖 --temperament "khó tính, chăm chỉ" \
  --tools "read, glob, grep, bash" --json
```

Use the canonical member name returned in the result (`id`). Check the returned description, `owns`, `antiJobs`, `oversight`, `proofRequirements`, temperament, tools, skills and inbox setting. A duplicate name is an error: reuse the existing member when suitable, otherwise choose a different name. Never overwrite an existing member or write agent identity files directly to bypass creation checks.

When the user requested creation only, report the member's name and capability. When work is also requested, call `message_agent` with the saved name and a bounded task including `expected_proof` and `boundaries`. Keep Main responsible for integrating and checking the result. Do not claim a member has performed work merely because it was created.
