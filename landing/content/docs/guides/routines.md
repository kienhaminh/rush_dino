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
- **Long runs pause and ask:** Nobody watches a routine run, so when one uses up its step allowance it pauses and asks in the chat it reports to, and under **Needs you** in the sidebar. The card says how the run was going (**Keep going?**, **Here's what I found**, or **Something's wrong**) and offers **Keep going**, which gives it a fresh allowance, or **Stop here**, which has the bot write its answer from what it has. With no answer within 30 minutes, it stops there and answers. Quiet routines, and routines that report to Telegram, skip the question and answer from what they have.

## Quiet mode vs. outbound mode

- **Quiet runs (default for checks):** The server keeps a receipt and run history for every execution, but only posts a message into your chat when the requested condition is actually met — no noisy empty updates.
- **Outbound mode:** For routines that need to send messages to teammates, channels, or dispatch Board work on every run, run the routine with quiet mode off.
