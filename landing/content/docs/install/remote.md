---
title: "Remote Server"
description: "Run RushDino around the clock on a Linux VPS, with Docker Compose, or on Railway."
---

Run the RushDino server on an always-on host if you want routines, Dreaming, and Telegram channels to continue while your laptop is asleep.

## Linux VPS (systemd)

On a Linux host with `systemd`, run the server installer. It installs the service, opens TCP port `28843` in supported host firewalls, and prints a one-time connect code:

```bash
curl -fsSL https://raw.githubusercontent.com/kienhaminh/rush_dino/main/scripts/install.sh | sudo bash -s -- --server
```

Allow TCP `28843` from your computer in your cloud firewall. Keep the local API port `28847` private. The installer configures the HTTPS port each time you run it with `--server`.

The server creates its own certificate. Desktop uses the certificate pin in the connect code to verify the server. If the installer shows an address your computer can't reach, generate a new code with the public IP or hostname of your VPS.

```bash
rushdino connect-code --url https://your-host.example:28843
```

To use that address for future codes, append `--url https://your-host.example:28843` to the installer command. Then [pair RushDino Desktop](#pair-rushdino-desktop).

If you already have the CLI and a running service, enable HTTPS on the server and check the connection settings.

```bash
rushdino init --remote --url https://your-host.example:28843
rushdino restart
rushdino doctor --remote
rushdino connect-code
```

Replace `your-host.example` with your server's hostname or public IP. Open TCP `28843` in the host firewall for this manual setup. If you use a reverse proxy, point it at the remote listener and keep the local API private. Forwarded requests require a registered device key to access private data.

Bots read video, voice notes and PDFs a model can't take directly with `ffmpeg` and `poppler-utils`. The Docker and Railway images include both; on a VPS, install them with your package manager, for example `sudo apt-get install ffmpeg poppler-utils`.

## Docker Compose

From a repository checkout, configure `RUSHDINO_PUBLIC_URL` to the HTTPS address Desktop can reach and start the stack using [deploy/docker/compose.yml](https://github.com/kienhaminh/rush_dino/blob/main/deploy/docker/compose.yml):

```bash
docker compose -f deploy/docker/compose.yml up -d
docker compose -f deploy/docker/compose.yml exec rushdino rushdino connect-code
```

Desktop connects over HTTPS on port `28843` and signs requests with its own device key. To store media uploads and generated images in S3-compatible object storage (Railway Bucket, Cloudflare R2, AWS S3, GCS S3 interop, or MinIO), set `RUSHDINO_STORAGE__BACKEND=s3`, `RUSHDINO_STORAGE__BUCKET`, `RUSHDINO_STORAGE__ENDPOINT`, `AWS_ACCESS_KEY_ID`, and `AWS_SECRET_ACCESS_KEY`. You can also set `LITESTREAM_REPLICA_URL` for continuous SQLite backups to the same bucket.

## Database backups

With `RUSHDINO_BACKUP_BEFORE_MIGRATIONS=1`, RushDino keeps up to three automatic pre-migration copies in `backups/db/` beside the database. The server expires these copies after 14 days. Keep manual backups outside this folder. Startup and scheduled cleanup leave older data folders and backups beside the original database intact.

## Check for updates

Open **Check for Updates** from the app menu or open the updates panel to check both Desktop and the running server. **Settings → App** checks only Desktop. **Settings → Server** checks the connected server. A bundled server updates with Desktop.

Checking does not download a server binary. On a managed service, choose **Download Update** to prepare a release, then **Update Now** to install it. The service can also download or install releases automatically according to its update settings.

Desktop checks the server’s API version and level when connecting. **Server compatibility issue** means the app cannot safely show server data. Even identical version numbers can have different API levels. Choose **Check Again** after the administrator upgrades the server, or **Use Another Server** to switch.

Each new Desktop and server release includes `rushdino-compatibility.json`. Desktop checks its digest and matches it to the release tag. If compatibility information is missing or invalid, Desktop blocks that update. An older release can still run if its live API meets the requirements.

Desktop verifies the connected server before downloading the new app and again after you confirm installation. You can update Desktop separately if the server supports the new app. **Update Both** starts with the server. Desktop waits up to two minutes for the server to report the requested version or newer and pass compatibility checks before downloading the app. If verification fails, check the server before retrying.

A failed check leaves the other component's verified update available. Use **Retry Check** to refresh an incomplete result. If a development build needs server features beyond the latest release, connect to a compatible server or use a matching Desktop build.

## Railway

Before upgrading from 0.1.10, back up the entire volume and test the upgrade on a copy. The original 0.2.0 image cannot open a 0.1.10 database. Use a build with the 0.1.10 migration and pin its tested image digest until the next upgrade is verified. Bot duties move into instructions. Older Board tasks, notes, reviews and evidence remain in SQLite in `board_history`. They do not appear on the new Board or restart automatically. Recreate any work you still need. To roll back, restore the matching volume backup and previous image together.

For automatic upgrades on compatible versions, use the `haminhkien98/dinobot:latest` image with **Image Auto Updates** enabled. On Linux x86-64, set `RUSHDINO_INSTALL_CLIS=1` to download Codex, Claude Code, Antigravity and OpenCode outside the volume at startup. Set `RUSHDINO_DAILY_BACKUP=1` to keep three daily SQLite copies on the volume. Use separate storage for recovery if the volume is lost.

1. Deploy from the repository's [Railway guide](https://github.com/kienhaminh/rush_dino/blob/main/deploy/railway/README.md).
2. Mount a persistent volume at `/data`.
3. Generate a public domain for the service.
4. Optionally attach a Railway Bucket (or Cloudflare R2) and set `RUSHDINO_STORAGE__BACKEND=s3` / `LITESTREAM_REPLICA_URL`.
5. Generate a one-time connect code:

```bash
railway ssh -- rushdino connect-code
```

## Pair RushDino Desktop

1. Choose **Remote server** on the RushDino Desktop connection screen. If already connected, choose **Settings → Server → Switch server**.
2. Paste the one-time connect code, check the server address and computer name, and click **Connect**.
3. Keep the code private. It works once within 15 minutes. To pair another computer later, generate a fresh code with `rushdino connect-code` on the server.

If a saved server disconnects, check that the server is running and its address is reachable, then click **Reconnect**. Choose **Other connections** to switch servers or pair again.
