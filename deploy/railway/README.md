# Deploying a Private RushDino Server on Railway

This deploys a single-operator **RushDino** server on Railway with **Tailscale userspace networking** and **SQLite on a Railway Volume**. Nothing is published on a public Railway domain: RushDino Desktop reaches the server at `https://<TS_HOSTNAME>.<tailnet>.ts.net` through Tailscale Serve.

## 0. Prepare the tailnet (once)

1. In the [Tailscale admin console](https://login.tailscale.com/admin/dns), turn on **MagicDNS** and **HTTPS certificates**.
2. Create an [auth key](https://login.tailscale.com/admin/settings/keys). A tagged key (for example `tag:rushdino`) keeps the node from expiring; the key is only used on the first boot, after that the node's state lives on the volume.

If the deploy log prints `Serve is not enabled on your tailnet. To enable, visit: …`, open that link once; the server finishes starting by itself.

## 1. Create the service

Choose one source:

- **Image (recommended, deploys in seconds):** a Docker Image service with a numbered tag such as `haminhkien98/dinobot:0.1.4` for `linux/amd64`. GitHub releases also publish multi-arch images to GHCR.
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
| `RUSHDINO_SETUP_CODE` | Recommended | A one-time connect token for the first desktop; a template fills it with `${{secret()}}`. Accepted once at start; stays used after restarts |
| `LITESTREAM_REPLICA_URL` | Optional | S3 / Railway Bucket URL (e.g. `s3://my-bucket/rushdino/data.db`) for continuous SQLite backup |
| `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY` / `AWS_ENDPOINT_URL_S3` | With Litestream | Credentials for the bucket |

The image already sets `RUSHDINO_HOME=/data/rushdino`, `HOME=/data/home` and `RUSHDINO_BACKUP_BEFORE_MIGRATIONS=1`: before a new version migrates the database, the server copies it to `/data/rushdino/data.db.pre-migrate-<time>` and keeps the newest three copies.

## 3. Connect RushDino Desktop

On a computer in the same tailnet, open **RushDino Desktop**:

- **With `RUSHDINO_SETUP_CODE`:** paste its value as the connect code, enter `https://<TS_HOSTNAME>.<tailnet>.ts.net` (or press **Find on tailnet**) and press **Connect**.
- **Any later computer:** make a code that carries the address and paste only that:
  ```bash
  railway ssh -- rushdino connect-code
  ```
  or use Settings › Devices › Make code on a desktop that is already connected.
- **Without a code:** enter the address and press **Pair server**, then approve the short code it shows (for example `K7M-9P2`) with `railway ssh -- rushdino pair approve K7M-9P2` or in Settings › Devices on a connected desktop.

Each desktop gets its own key; `railway ssh -- rushdino devices list` shows them and `rushdino devices revoke <id>` stops one at once.

To check the setup from inside the service: `railway ssh -- rushdino doctor --remote`.

## 4. Shell guard

Bot shells run under Linux Landlock, which keeps the runtime home's credentials, database, update state and browser state out of reach and its configuration read-only. The deploy log says `bot shells run under the Landlock guard`, or warns when the host blocks Landlock; then bot shells run without the OS guard (the file tools still refuse those paths). `rushdino doctor --remote` shows the same.

## 5. Railway template

To publish a one-click template from the dashboard, use the settings above: source image `haminhkien98/dinobot:0.1.4`, a volume at `/data`, public networking off, and the variables `TS_AUTHKEY` (asked from the person deploying), `TS_HOSTNAME` (default `rushdino`) and `RUSHDINO_SETUP_CODE` = `${{secret(32, "abcdefghijklmnopqrstuvwxyz234567")}}` (a random one-time connect token).

## 6. Local Docker

[`deploy/docker/compose.yml`](../docker/compose.yml) runs the same image on any Docker host. Without Tailscale, for a quick test with RushDino Desktop on the same computer (it accepts plain HTTP only on loopback):

```bash
docker run --rm --name rushdino-dev \
  -p 127.0.0.1:28847:28847 \
  -e TAILSCALE_ENABLED=false \
  -e RUSHDINO_HOST=0.0.0.0 \
  -v rushdino-dev-data:/data \
  ghcr.io/kienhaminh/rushdino-server:latest
docker exec rushdino-dev rushdino connect-code --url http://127.0.0.1:28847
```

## 7. Publish and deploy the official Docker Hub image

Choose an unused numeric image version. For example, to release the version after `0.1.4`, run this from the repository root:

```bash
./scripts/publish-server.sh 0.1.5
```

The command needs Git, Python 3, curl, Docker Buildx with push access to `haminhkien98/dinobot`, and a Railway CLI session with write access to the `rushdino-server` production project. To check which project the CLI can reach, run:

```bash
railway status --project 592c0fc2-49f1-4ba9-ad45-e95158cc3bfd --environment 6122bd12-5e5e-4923-a3c5-9cd8cdf3ab50
```

The script builds the committed source from `origin/dev` for `linux/amd64`. It boots the image with a disposable volume, checks `/healthz`, restarts the container and checks that it reopened the same SQLite file. To run only these local checks, use `./scripts/publish-server.sh --no-push`.

After the checks pass, the script publishes the numbered tag and compares its registry manifest with the tested image. It then sets the production service’s **Source Image** to that tag, for example `haminhkien98/dinobot:0.1.5`. That change triggers a Railway deployment. Keep Railway image auto-updates disabled so the release command selects each production version.

If the Railway step fails after publication, the numbered image stays on Docker Hub. Retry with the same version and identical image, or select that published tag in **Settings → Source** and deploy the change. To roll back, select the previous published version there. Publish each version from one machine at a time.
