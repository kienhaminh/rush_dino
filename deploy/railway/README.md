# Deploying a Private RushDino Server on Railway

This deploys a single-operator **RushDino** server on Railway with **Tailscale userspace networking** and **SQLite on a Railway Volume**. Nothing is published on a public Railway domain: RushDino Desktop reaches the server at `https://<TS_HOSTNAME>.<tailnet>.ts.net` through Tailscale Serve.

## 0. Prepare the tailnet (once)

1. In the [Tailscale admin console](https://login.tailscale.com/admin/dns), turn on **MagicDNS** and **HTTPS certificates**.
2. Create an [auth key](https://login.tailscale.com/admin/settings/keys). A tagged key (for example `tag:rushdino`) keeps the node from expiring; the key is only used on the first boot, after that the node's state lives on the volume.

If the deploy log prints `Serve is not enabled on your tailnet. To enable, visit: …`, open that link once; the server finishes starting by itself.

## 1. Create the service

Choose one source:

- **Image (recommended, deploys in seconds):** a Docker Image service with `ghcr.io/kienhaminh/rushdino-server:dev` (built from `dev` for `linux/amd64` and `linux/arm64`; release tags follow once a release ships the image).
- **Repository:** a service connected to this repository; `deploy/railway/railway.toml` builds `deploy/railway/Dockerfile` (about five minutes per deploy).

Then in the service settings:

1. **Volume** mounted at `/data`. It holds `/data/rushdino` (the runtime home: `data.db`, `credentials.toml`, configuration), `/data/home` (HOME: the bots' CLI sign-ins, git config and SSH keys) and `/data/tailscale` (the node's state).
2. **Public Networking off**: no `*.up.railway.app` domain.
3. **App Sleeping off**: keeps Tailscale, channels and routines online.
4. **Replicas = 1**: one server per volume.

## 2. Variables

| Variable | Required | Purpose |
| --- | --- | --- |
| `TS_AUTHKEY` | First boot | Tailscale auth key; ignored once the node is logged in |
| `TS_HOSTNAME` | Recommended | Tailnet name, e.g. `rushdino-cloud` → `https://rushdino-cloud.<tailnet>.ts.net` (default `rushdino`) |
| `TAILSCALE_ENABLED` | Default `true` | `false` serves only `127.0.0.1` inside the container (local testing) |
| `LITESTREAM_REPLICA_URL` | Optional | S3 / Railway Bucket URL (e.g. `s3://my-bucket/rushdino/data.db`) for continuous SQLite backup |
| `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY` / `AWS_ENDPOINT_URL_S3` | With Litestream | Credentials for the bucket |

The image already sets `RUSHDINO_HOME=/data/rushdino`, `HOME=/data/home` and `RUSHDINO_BACKUP_BEFORE_MIGRATIONS=1`: before a new version migrates the database, the server copies it to `/data/rushdino/data.db.pre-migrate-<time>` and keeps the newest three copies.

## 3. Pair RushDino Desktop

1. On a computer in the same tailnet, open **RushDino Desktop** and add `https://<TS_HOSTNAME>.<tailnet>.ts.net`. The app shows a short code (for example `K7M-9P2`).
2. Approve it on the server:
   ```bash
   railway ssh -- rushdino pair approve K7M-9P2
   ```

To check the setup from inside the service: `railway ssh -- rushdino doctor --remote`.

## 4. Shell guard

Bot shells run under Linux Landlock, which keeps the runtime home's credentials, database, update state and browser state out of reach and its configuration read-only. The deploy log says `bot shells run under the Landlock guard`, or warns when the host blocks Landlock; then bot shells run without the OS guard (the file tools still refuse those paths). `rushdino doctor --remote` shows the same.

## 5. Railway template

To publish a one-click template from the dashboard, use the settings above: source image `ghcr.io/kienhaminh/rushdino-server:dev`, a volume at `/data`, public networking off, and the variables `TS_AUTHKEY` (asked from the person deploying) and `TS_HOSTNAME` (default `rushdino`).

## 6. Local Docker

[`deploy/docker/compose.yml`](../docker/compose.yml) runs the same image on any Docker host. Without Tailscale, for a quick test with RushDino Desktop on the same computer (it accepts plain HTTP only on loopback):

```bash
docker run --rm --name rushdino-dev \
  -p 127.0.0.1:28847:28847 \
  -e TAILSCALE_ENABLED=false \
  -e RUSHDINO_HOST=0.0.0.0 \
  -v rushdino-dev-data:/data \
  ghcr.io/kienhaminh/rushdino-server:dev
docker exec rushdino-dev rushdino pair approve <CODE>
```
