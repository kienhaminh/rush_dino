---
title: "Routines & Schedules"
description: "Run recurring checks and background tasks automatically, with quiet mode or direct notifications."
---

**Routines** let Dino and your teammates run scheduled work automatically while your server is running — whether on your Mac or on a [Remote Server](../install/remote.md).

## How routines work

You can ask Dino in plain language to set up a recurring check or scheduled task (for example, checking a status every morning or summarizing updates on a cadence).

- **Separate execution:** Scheduled checks run independently from your active foreground chat so they never interrupt what you are typing.
- **Destination routing:** Chat-created routines remember where they came from (Desktop or a paired [Telegram](../channels/telegram.md) chat) and deliver results back to the right place.
- **Updating or cancelling:** Asking Dino to pause, cancel, or change the time of a routine invalidates the older schedule cleanly.
- **Limits:** A routine runs at most every 15 minutes, and up to 20 routines can be on at once. Each run is a full bot turn on your subscription, so faster loops mostly burn quota. A routine saved with a shorter schedule before this limit keeps running, every 15 minutes.

## Quiet mode vs. outbound mode

- **Quiet runs (default for checks):** The server keeps a receipt and run history for every execution, but only posts a message into your chat when the requested condition is actually met — no noisy empty updates.
- **Outbound mode:** For routines that need to send messages to teammates, channels, or dispatch Board work on every run, run the routine with quiet mode off.
