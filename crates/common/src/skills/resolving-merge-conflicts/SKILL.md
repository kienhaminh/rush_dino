---
name: resolving-merge-conflicts
description: Resolve an in-progress git merge or rebase conflict while preserving both sides' intent. Use when a merge, rebase or cherry-pick stops on conflicts.
license: MIT; adapted from Matt Pocock's skills, see NOTICE.md
metadata:
  author: RushDino
  version: "1"
  source: mattpocock/skills resolving-merge-conflicts
allowed-tools: bash read edit grep
---

# Resolving merge conflicts

1. **See the state**: `git status`, the operation in progress, and every conflicting file.
2. **Find each side's intent**: read the commits that touched each hunk (`git log -p` on both sides), their messages, and any Spec revision or Decision they cite.
3. **Resolve every hunk**: keep both intents where they are compatible. Where they are not, keep the one that matches the merge's stated goal and note the trade-off. Invent no new behaviour.
4. **Run the project's checks** (type check, tests, formatter) and fix what the merge broke.
5. **Finish**: stage and commit, or `git rebase --continue` until every commit is applied. Report each trade-off you made.

Ask whoever started the merge before choosing between incompatible intents that change user-visible behaviour.
