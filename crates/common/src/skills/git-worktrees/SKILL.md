---
name: git-worktrees
description: Before you change code in a git repository that the user or other bots also use, work in your own git worktree and branch so nobody's changes collide. How to set one up, work in it, finish, and clean up.
metadata:
  category: coding
  tags: git, worktree, branch, parallel, coding
allowed-tools: bash read
---

# Git Worktrees

A worktree is another checkout of the same repository, in its own folder and on its own branch. Several bots can change one repository at once without overwriting each other, and the user's checkout (often the running app) stays as it is.

## When

- Use one when you will edit files in a repository the user or other bots also work in.
- Skip it for read-only work, a small fix the user asked you to make in place, or a folder that is not a git repository.
- The repository's own instructions (AGENTS.md and similar) win where they say otherwise.

## Set up

From the repository root (`git rev-parse --show-toplevel`):

```bash
git fetch origin
git worktree add -b <branch> <path> <base>
```

- `<base>`: where the work starts, usually the default branch (`git symbolic-ref --short refs/remotes/origin/HEAD`), or the branch you were asked to continue.
- `<branch>`: `<your-bot-name>/<short-task>`, such as `writer/fix-login-timeout`.
- `<path>`: beside the repository, `../<repo>.worktrees/<short-task>`, so the repository's watchers, builds and searches do not pick it up. If you may only write inside the repository, use `.worktrees/<short-task>` and add `.worktrees/` to `.git/info/exclude`.
- A new worktree has no build output, installed dependencies or untracked local files (`.env`). Install dependencies there; never copy secrets, ask if the task needs them.
- Check `git worktree list` first: if another bot already works on the same files, agree with it (`message_agent`) before you start.

## Work in it

- Give the worktree folder as `cwd` to `bash` and `background_process`, and use absolute paths under it for `read`, `edit` and `write`. Do not touch the original checkout.
- Commit in small steps on your branch, and run the repository's checks inside the worktree.

## Finish

- Report the branch, the worktree path, what changed and which checks passed.
- Push, open a pull request or merge only when the request or the repository's instructions call for it.

## Clean up

- When the branch is merged or the work is dropped, stop processes you started there, then `git worktree remove <path>` and `git branch -d <branch>`.
- Remove only your own worktrees. Never use `--force` on one that holds changes you did not make. `git worktree prune` clears entries whose folder is already gone.

## Keep this skill current

When the user corrects how worktrees should be handled (where they go, branch names, when to clean up), add the rule to this file, briefly, at the path `skill_load` returned, so every bot follows it next time.
