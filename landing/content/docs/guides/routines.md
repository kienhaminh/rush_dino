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
- **Long runs pause and ask:** Nobody watches a routine run, so when one uses up its step allowance it pauses and asks in the chat it reports to, and under **Needs you** in the app's Needs You sheet. The card says how the run was going (**Keep going?**, **Here's what I found**, or **Something's wrong**) and offers **Keep going**, which gives it a fresh allowance, or **Stop here**, which has the bot write its answer from what it has. With no answer within 30 minutes, it stops there and answers. Quiet routines, and routines that report to Telegram, skip the question and answer from what they have.

## Quiet mode vs. outbound mode

- **Quiet runs (default for checks and one-shot check-ins):** The server keeps a receipt and run history for every execution, but only posts a message into your chat when the requested condition is actually met — returning `[NO_UPDATE]`, `[NO_REPLY]`, `[quiet]`, or an empty reply stays silent with no noisy updates.
- **Outbound mode:** For routines that need to send messages to teammates, channels, or dispatch Board work on every run, run the routine with quiet mode off.

## Scheduled playbooks

Instead of copying a repeatable workflow into a static prompt that drifts over time, bind a routine directly to an installed [Skill](skills.md) (`skillName`) with optional per-routine JSON settings (`playbookSettings`, up to 8 KiB).

- **Live skill loading:** On every run, RushDino loads the current `SKILL.md` for that skill and passes your settings as run data. When you or [Dreaming](dreaming.md) update the skill, every bound routine picks up the improvement automatically.
- **Safe failure:** If the bound skill is deleted or disabled, the run is marked `blocked` with a clear error instead of running with an empty prompt.
- **Default schedules:** If a skill declares `metadata.default_schedule`, creating a new routine from it pre-fills that cadence.

## One-shot check-ins

A **one-shot check-in** (`scheduleKind: "once"`) wakes a bot once at a future time (`runAt` or `afterSeconds`), reads recent context from the originating thread (`same_thread` delivery), and posts back only if there is something new to report.

- **Runs once:** As soon as the check-in is dispatched, the server disables it automatically so it never repeats.
- **Limits:** Up to **10** active one-shot check-ins server-wide and **3** per chat (delays between 1 minute and 30 days). Chained follow-ups via `parentRoutineId` allow at most **3** re-arms.
- **Watch mode in channels:** In active outside [Telegram](../channels/telegram.md) groups, bots can schedule bounded one-shot check-ins for their own channel (5 minutes to 24 hours ahead, 1 pending per bot per channel, quiet by default, max 1 re-arm). Recurring routines cannot be created or edited from outside channels.

## Event triggers

Besides schedules, a bot can wake when another service sends an event, such as a new helpdesk ticket or a failed CI run. An operator registers the trigger through the server API (`/api/event-triggers`), and the service posts its events to the trigger.

- **Event filter:** which event names matter, such as `ticket.*`, a comma-separated list, or `*` for all.
- **Condition in plain words:** optional, for example "only when a customer is complaining". Each event that passes the filter gets one short check on the bot's own model, with tools off, that sees only the condition and that event. An event that does not meet the condition is recorded as skipped and never starts a bot turn. If the check cannot run, the event still goes through and the bot is told to judge it itself.
- **Test a condition:** `POST /api/event-triggers/<id>/test` with a condition checks it against the trigger's latest events (up to 10) and says which would have woken the bot and why. Nothing is sent and no bot wakes. The payloads of each trigger's latest 50 events are kept for this.
- **Bursts:** events that arrive before the bot has started on an earlier event fold into that same wake, up to 20 events per wake.
- **Limits:** each trigger passes at most 30 events to its bot in an hour and 720 in a day. Events over the limit are recorded as capped. Cooldowns and duplicate event keys still apply.

## Deterministic self-healing & long-horizon goals

RushDino keeps background work quiet and avoids waking a model for routine infrastructure checks:

- **Deterministic watchdog:** On the configured interval (default 5 minutes), pure Rust checks fail orphaned `queued`/`running` runs that no longer have a live worker handle (never touching `waiting` or aborted runs) and stop any leaked processes so existing recovery handles the rest.
- **Stalled Board tasks:** Assigned tasks left `in_progress` for 6+ hours with no active wait or run receive up to **2** normal inbox recovery wakes with cooldowns. After those attempts, the task moves to `needs_you` with a system note so it appears in **Needs you**. Overdue task waits are handled solely by the wait scheduler.
- **Long-horizon goals as routines:** Goals are recurring routines with normalized goal metadata (`goal`: `desiredOutcome`, optional `completionCriteria`, `nextStep`, `maxChecks` 1..=168, `expiresAt`). They run through the single routine pipeline with full abort, process cleanup, auto-pause, quiet-reply suppression, and per-run traces/metrics. Check limits advance atomically at dispatch and cannot be reset by progress updates, and background goal mutations (`update_goal`, `complete_goal`, `block_goal`, `abandon_goal`) are locked to the running goal.
- **Board follow-ups (`follow_up`):** `follow_up` stays strictly for isolated, no-tool, cryptographically verified Board assignment checks.
- **Control plane (`Settings › Background`):** View live worker usage and active background runs (with one-click **Stop**), tune dynamic runtime limits, configure quiet hours and attention guard policy (with **Deliver now** when deferred notices are waiting), toggle heartbeat scheduling and deterministic self-healing, adjust the watchdog interval (5 min to 1 h), and pause, resume, or delete long-horizon goals and Board follow-ups.

## Runtime limits & attention guard

RushDino keeps autonomous background work bounded and quiet via `[limits]` and `[notifications]` in `config.toml` (hot-reloaded through `PATCH /api/config` and **Settings › Background**):

- **Dynamic concurrency & schedule limits (`[limits]`):** Tune `max_concurrent_inbox_workers` (1–16, default 4), `max_concurrent_follow_ups` (1–8, default 2), `max_concurrent_subagents` (1–16, default 4), `max_active_routines` (1–100, default 20), and `max_active_one_shots` (1–50, default 10). Lowering a worker limit lets in-flight work finish cleanly before shrinking.
- **Zero-distraction attention guard (`[notifications]`):** Applies strictly to proactive background deliveries (`routine`, `goal`, `follow_up`). Direct user replies, `request_user_input` cards, and `needs_you` escalations are never gated or delayed:
  - **Deduplication:** Identical proactive messages to the same destination within `dedup_window_secs` (60–86400, default 3600) are suppressed.
  - **Quiet hours:** Overnight or daytime `HH:MM` windows (`quiet_hours_start` / `quiet_hours_end`, evaluated in `timezone`, defaulting to UTC). When `batch_digest_during_quiet_hours` is enabled (default `true`), held notices are delivered together as a single digest when quiet hours end (or immediately via **Deliver now**).
  - **Hourly rate cap:** Proactive deliveries above `max_proactive_per_hour` (1–60, default 6) per destination are suppressed to prevent burst catch-up storms.
