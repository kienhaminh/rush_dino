---
name: software-development
description: Implement a feature, refactor code or change an existing software project across files.
metadata:
  category: coding
---

# Software development

Trace the requested behavior from its entry point to the code that owns it. Check project instructions, existing changes and the test covering that behavior before editing.

For a refactor, identify callers and the observable behavior to preserve. Move the callers and remove the replaced implementation together. Keep user changes intact. When persistence or public APIs change, verify how existing data and older clients behave.

Run the smallest test that exercises the changed behavior, then verify affected callers. Inspect the final diff for unrelated edits. Report what ran, any checks that could not run and their impact.
