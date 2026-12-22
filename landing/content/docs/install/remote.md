---
title: "Remote Server"
description: "Host RushDino 24/7 on a Linux VPS, Tailscale, Docker Compose, or Railway."
---

Run the RushDino server on an always-on host if you want routines, Dreaming, and Telegram channels to continue while your laptop is asleep.

## Linux VPS (systemd)

On a Linux host with `systemd`, run the server installer. It installs the service, opens TCP port `28843` in supported host firewalls, and prints a one-time connect code:

```bash
curl -fsSL https://raw.githubusercontent.com/kienhaminh/rush_dino/main/scripts/install.sh | sudo bash -s -- --server
```

Useful flags:

- `--tailscale` — configure private access over Tailscale instead of exposing a public port.
- `--url https://your-host.example:28843` — specify the exact HTTPS address Desktop should reach.

Bots read video, voice notes and PDFs a model can't take directly with `ffmpeg` and `poppler-utils`. The Docker and Railway images include both; on a VPS, install them with your package manager, for example `sudo apt-get install ffmpeg poppler-utils`.

## Tailscale

Use **Tailscale** in Desktop to request approval over your private network. If you already have a one-time connect code from the installer, you can use **Remote server** instead.

1. **On the server**, set up RushDino with Tailscale Serve. For a new Linux VPS, add `--tailscale` after `--server` in the installer command above. Follow the sign-in and HTTPS prompts.
2. **On this computer**, [install Tailscale](https://tailscale.com/download), sign in and connect to the same Tailscale network as the server.
3. In RushDino Desktop, choose **Tailscale → Find servers** and select your server. If it isn't listed, choose **Enter address manually** and paste the HTTPS address printed by the installer, such as `https://studio.example.ts.net`.
4. Check the server address and your device name. Use **Back to search** to choose a different server, or click **Request pairing**. Desktop displays a six-character approval code.
5. **On the server**, run the command shown in Desktop, replacing `CODE` with the displayed code.

```bash
rushdino pair approve CODE
```

You can also approve the matching device and code in **Settings → Server** on a desktop already connected to that server. The new desktop connects automatically after approval.

If a saved server disconnects, check that Tailscale is connected on both devices and click **Reconnect**. Choose **Other connections** to switch servers or pair again. If the server requires a connect code, follow [Pair RushDino Desktop](#pair-rushdino-desktop).

## Docker Compose

From a repository checkout, configure `RUSHDINO_PUBLIC_URL` to the HTTPS address Desktop can reach and start the stack using [deploy/docker/compose.yml](https://github.com/kienhaminh/rush_dino/blob/main/deploy/docker/compose.yml):

```bash
docker compose -f deploy/docker/compose.yml up -d
docker compose -f deploy/docker/compose.yml exec rushdino rushdino connect-code
```

The container image runs without bundled Tailscale and connects over HTTPS via the remote port (with Ed25519 per-device signatures and one-time connect codes). To store media uploads and generated images in S3-compatible object storage (Railway Bucket, Cloudflare R2, AWS S3, GCS S3 interop, or MinIO), set `RUSHDINO_STORAGE__BACKEND=s3`, `RUSHDINO_STORAGE__BUCKET`, `RUSHDINO_STORAGE__ENDPOINT`, `AWS_ACCESS_KEY_ID`, and `AWS_SECRET_ACCESS_KEY`. You can also set `LITESTREAM_REPLICA_URL` for continuous SQLite backups to the same bucket.

## Railway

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
2. Paste the one-time connect code, check the server address and device name, and click **Connect**.
3. Treat the connect code as a secret. To pair another computer later, generate a fresh code with `rushdino connect-code` on the server.
