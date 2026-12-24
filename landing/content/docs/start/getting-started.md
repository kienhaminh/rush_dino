---
title: "Getting Started"
description: "Go from zero to your first AI team task on macOS or a self-hosted server."
---

RushDino pairs an open-source desktop app with a server you control. You start with **Dino** — your main assistant — and can add specialized teammates whenever you need them.

## 1. Install RushDino Desktop

On macOS, download the `.dmg` from [Desktop releases](https://github.com/kienhaminh/rush_dino/releases?q=desktop-v) (Apple Silicon is the default build; Intel builds are listed when available), open it, and drag **RushDino** into **Applications**.

On Windows x64, download `RushDino-Windows-x64.exe` from the same releases page. See the [Windows guide](../install/windows.md) for details.

## 2. Start the server

If you want RushDino to run on your Mac, install the CLI and start the local service:

```bash
curl -fsSL https://raw.githubusercontent.com/kienhaminh/rush_dino/main/scripts/install.sh | bash
```

Then initialize and start the daemon:

```bash
rushdino init
rushdino start
rushdino status
```

Open **RushDino Desktop** and choose **This computer**. Desktop checks for the local server every few seconds. When it appears, click **Use local server**. Closing or quitting Desktop leaves the background service running so scheduled tasks and Telegram messages keep working.

<Tip>
Want your team running 24/7 while your laptop is asleep? Skip the local server and follow the [Remote Server guide](/install/remote) for Linux VPS, Docker, or Railway.
</Tip>

### Reconnect to a server

If Desktop loses the connection, check your network and make sure the server is running. On a Mac, run `rushdino status` and use `rushdino start` if the service has stopped. Click **Try again** or **Reconnect** in the status message.

In **Settings → Server**, click **Reconnect** to retry the current server or **Switch server** to open connection options. In the reconnect dialog, choose **Other connections** to see saved servers or set up another connection. If only live updates are paused, Desktop keeps trying to restore them automatically.

## 3. Connect a model

In an empty chat, click **Connect provider** or open **Settings → Providers** in RushDino Desktop.

Sign in to ChatGPT or Claude, select a coding CLI installed on the connected server, or add an API key for **OpenRouter** or **Vercel AI Gateway**. Auto prefers direct sign-in over the matching CLI. On a remote server, choose a server CLI explicitly if you want to use it.

See [Models & Providers](../models/providers.md) for full details on model selection and per-bot tiers.

## 4. Try your first task in a Space

1. Open **My Space** in RushDino Desktop.
2. Click **New → Copy files here…** and pick a short text or Markdown file (for example, meeting notes).
3. Open the file and ask in its chat:

> Turn these notes into a checklist. Save it as `checklist.md` in this Space and leave the original untouched.

4. Open `checklist.md` in **My Space** to review it alongside your original notes.

## Desktop app settings

**Settings → App** holds settings for this desktop alone, whichever server it connects to: **Appearance** (System, Light or Dark), your avatar, on a Mac the [menu bar icon](/install/macos#rushdino-in-the-menu-bar) and its shortcut, the app version with **Check for desktop updates**, and **Developer mode**, which adds message traces and diagnostic tabs.
