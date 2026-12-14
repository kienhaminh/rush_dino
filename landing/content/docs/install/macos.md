---
title: "macOS Setup"
description: "Install RushDino Desktop and run the local server on Apple Silicon or Intel Macs."
---

## Install RushDino Desktop

Download the latest `.dmg` from [Desktop releases](https://github.com/kienhaminh/rush_dino/releases?q=desktop-v). The automated build targets Apple Silicon; on Intel Macs, pick a release that includes an Intel build.

Open the `.dmg` and drag **RushDino** into **Applications**.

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

## Managing the background service

Closing Desktop leaves the background service running so scheduled routines and Telegram channels stay active.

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
