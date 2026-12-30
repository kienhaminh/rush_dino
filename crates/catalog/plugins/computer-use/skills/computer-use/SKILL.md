---
name: computer-use
description: Operate native Mac application windows and verify desktop changes with computer_use.
metadata:
  category: productivity
---

# Computer Use

Identify the target window and inspect its current controls. Prefer background operations. Use foreground control only with explicit operator permission. Recheck the window after dialogs or focus changes.

Keep actions short around saves and external effects. Check which steps completed before retrying. Inspect the resulting state and release control with `finish`. Report any action whose outcome remains uncertain.
