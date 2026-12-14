---
name: git-worktrees
description: Isolate concurrent changes in a shared Git repository without disturbing existing work.
metadata:
  category: coding
  tags: git, worktree, branch, parallel, coding
allowed-tools: bash read
---

# Git Worktrees

Use a separate checkout when edits could collide with another writer or disrupt a running app. Read-only work needs none. Follow the user's requested checkout and the repository's instructions.

Check `git status --short --branch` and `git worktree list`. Coordinate overlapping edits. Choose the requested base revision, fetching only if needed. A new worktree starts from committed files and will omit local edits, dependencies and secrets.

```bash
git worktree add -b <branch> <path> <base>
```

Choose a writable path outside the source tree when possible. Set the new directory as `cwd` for commands and use its paths for file operations. Verify the changes there. Commit, push or merge only when authorized.

Report the checkout path, branch and verification results. Before authorized cleanup, stop processes you started there, check for uncommitted or unmerged work and remove only your own clean checkout with `git worktree remove <path>`. Keep the branch unless its deletion was requested.
