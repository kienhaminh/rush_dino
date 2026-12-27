---
title: "macOS Setup"
description: "Install RushDino Desktop and run the local server on Apple Silicon or Intel Macs."
---

## Install RushDino Desktop

Download the latest `.dmg` from [Desktop releases](https://github.com/kienhaminh/rush_dino/releases?q=desktop-v). The automated build targets Apple Silicon; on Intel Macs, pick a release that includes an Intel build.

Open the `.dmg` and drag **RushDino** into **Applications**.

On macOS 26 and later, page toolbars, browser tabs, and floating tools use Liquid Glass. This includes message actions, text formatting tools, and the controls over media previews. They switch to solid backgrounds in full screen or when you turn on **Reduce transparency** in Accessibility settings.

## Install and start the local server

The Desktop app connects to a RushDino server. To run it locally on your Mac, install the CLI:

```bash
curl -fsSL https://raw.githubusercontent.com/kienhaminh/rush_dino/main/scripts/install.sh | bash
```

If the installer updates your shell `PATH`, open a new terminal tab before running `rushdino`:

```bash
rushdino init
rushdino start
rushdino status
```

Open **RushDino Desktop** and select the local server when it appears.

## RushDino in the menu bar

RushDino's icon stands in the menu bar, so you can see how your bots are doing without leaving the app you are in. Click it, or press `⌥⇧Space` anywhere, and a small panel opens under it. The first line says how things stand, and the rest follows with the most pressing first:

- **Stuck**: work that doesn't go on by itself, and why. A bot was paused, a task waits longer than it was meant to, or its bot stopped before it was done and has left it for an hour.
- **Needs you**: questions you can answer right there, and tasks left for you to check.
- **In progress**: every bot at work with its task, the step it is on and how long it has been at it, then the tasks that wait for something.
- **Done**: the last tasks finished in the past few hours.
- **Resting** and **Quota**: the bots that are free, and what is left of each subscription.

Click a line to open its task or its bot's chat. The row at the bottom writes to Dino: type or dictate, press `Return`, and the answer appears above it. Press `Esc` or click anywhere else to close the panel. What you were writing stays in the row.

The icon says the same at a glance. Dino is awake while a bot works and asleep when all of them rest. A number counts what is stuck or needs you, and a dot means Dino answered and you haven't looked yet. The icon is dimmed while the app has no server.

**Closing the window keeps RushDino running.** Your bots can still work on the files of this Mac, and the icon or the Dock brings the window back. To quit, press `⌘Q`, or right-click the icon and choose **Quit RushDino**.

In **Settings → App** you can switch off the shortcut, or the icon. Without the icon, closing the window quits RushDino.

## Managing the background service

Quitting Desktop leaves the background service running so scheduled routines and Telegram channels stay active.

- Check status: `rushdino status`
- Stop the server: `rushdino stop`
- Watch logs in your terminal: `rushdino start --foreground`

## Building the CLI from source

If you are testing an unreleased checkout of RushDino and Desktop reports a server version mismatch, build the CLI from source with Rust installed:

```bash
git clone https://github.com/kienhaminh/rush_dino.git
cd rush_dino
RUSHDINO_BUILD_FROM_SOURCE=1 ./scripts/install.sh
rushdino init
rushdino start
```
