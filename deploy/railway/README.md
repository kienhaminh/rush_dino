# Deploying Private RushDino Server on Railway

This setup deploys a single-operator **RushDino** backend on Railway with **Tailscale userspace networking** (`--tun=userspace-networking`) and **SQLite on a persistent Railway Volume**. No public Railway domain is needed.

## 1. Deployment Options & Railway Service Settings

Choose one of two deployment modes on Railway:

- **Option A — Deploy from GitHub repo:** Create a service connected to this repository (`deploy/railway/railway.toml` configures `deploy/railway/Dockerfile` automatically).
- **Option B — Deploy prebuilt GHCR image:** Create a Docker Image service pointing to `ghcr.io/kienhaminh/rushdino-server:latest` (or pin a release tag such as `v0.1.3`; published multi-arch for `linux/amd64` and `linux/arm64`).

Then configure the Railway service:

1. **Mount a Volume** at `/data` (holds `/data/rushdino` for `data.db`, `credentials.toml`, workspaces, and `/data/tailscale` for `tailscaled.state`).
2. **Disable Public Networking** (do not generate a `*.up.railway.app` domain; all traffic arrives over Tailscale).
3. **Disable App Sleeping** (keeps Tailscale, Telegram polling, Dreaming, and loops online).
4. Keep **Replicas = 1** (single-instance runtime attached to the volume).

## 2. Environment Variables

| Variable | Required | Purpose |
| --- | --- | --- |
| `TS_AUTHKEY` | Yes (first boot) | Reusable, tagged Tailscale auth key |
| `TS_HOSTNAME` | Recommended | Tailnet MagicDNS name (e.g. `rushdino-cloud` → `https://rushdino-cloud.<tailnet>.ts.net`) |
| `TAILSCALE_ENABLED` | Default `true` | Set to `false` for local Docker testing without Tailscale |
| `RUSHDINO_HOME` | Default `/data/rushdino` | Persistent runtime home on the Railway Volume |
| `RUSH_DINO_API_SECRET` | Optional | Leave unset to auto-generate into `/data/rushdino/credentials.toml` on the volume |
| `LITESTREAM_REPLICA_URL` | Optional | S3 / Railway Bucket URL (e.g. `s3://my-bucket/rushdino/data.db`) for continuous SQLite backup |
| `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY` / `AWS_ENDPOINT_URL_S3` | If using Litestream | Credentials for your Railway Bucket or S3-compatible store |

## 3. Pairing RushDino Desktop

1. Open **RushDino Desktop** on your machine (connected to the same tailnet).
2. Connect to `https://<TS_HOSTNAME>.<tailnet>.ts.net` — Desktop displays a short verification code (e.g. `K7M-9P2`).
3. Approve it on the Railway service without exposing any secret:
   ```bash
   railway ssh -- rushdino pair approve K7M-9P2
   ```

## 4. Landlock Note in Containers

If Railway's container seccomp profile blocks Linux Landlock ABI 3+, RushDino automatically detects that the write fence is unavailable (`GET /healthz` reports `shell_fence: "unavailable"`) and applies the documented unfenced safety checks. If desired for an isolated container, you can set `security.sandbox = false` in `/data/rushdino/config.toml` (in-process file tools still block reading `credentials.toml` and `data.db*`, and `RUSH_DINO_API_SECRET` is scrubbed from the server environment before threads or shells spawn).

## 5. Local Docker Testing (No Tailscale)

To test the container image, volume persistence, pairing, and Landlock behavior locally without `TS_AUTHKEY`:

```bash
docker build -f deploy/railway/Dockerfile -t rushdino-server .
docker run --rm --name rushdino-dev \
  -p 127.0.0.1:28847:28847 \
  -e TAILSCALE_ENABLED=false \
  -e RUSHDINO_HOST=0.0.0.0 \
  -v rushdino-dev-data:/data \
  rushdino-server
```

Approve a local pairing request inside the running container:

```bash
docker exec rushdino-dev rushdino pair approve <CODE>
```
