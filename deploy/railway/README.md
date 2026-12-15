# Deploying a RushDino Server on Railway

This deploys a single-operator **RushDino** server on Railway with **SQLite on a Railway Volume**. RushDino Desktop reaches it at the service's public domain (`https://<name>.up.railway.app`), where Railway's edge serves HTTPS and passes requests to the server's remote port. That port lets in only desktops registered with a one-time connect code, each signing every request with its own key; the operator's API secret and code-less pairing are refused there. **Tailscale is optional** (section 4) for a server with no public address at all.

## 1. Create the service

Choose one source:

- **Image (recommended, deploys in seconds):** a Docker Image service with a numbered tag such as `haminhkien98/dinobot:0.1.4` for `linux/amd64`. GitHub releases also publish multi-arch images to GHCR.
- **Repository:** a service connected to this repository; `deploy/railway/railway.toml` builds `deploy/railway/Dockerfile` (about five minutes per deploy).

Then in the service settings:

1. **Volume** mounted at `/data`. It holds `/data/rushdino` (the runtime home: `data.db`, `credentials.toml`, configuration), `/data/home` (HOME: the bots' CLI sign-ins, git config and SSH keys) and, with Tailscale, `/data/tailscale` (the node's state).
2. **Public Networking → Generate Domain.** On Railway the server's remote port listens on `$PORT` (plain HTTP behind the edge), so Railway picks that port as the domain's target. The deploy log prints `RushDino ready for desktops at https://…` once the server knows its domain; redeploy once if it still says there is no public domain.
3. **App Sleeping off**: keeps channels and routines online.
4. **Replicas = 1**: one server per volume.

## 2. Variables

| Variable | Required | Purpose |
| --- | --- | --- |
| `RUSHDINO_SETUP_CODE` | Not used on Railway | Ignored on Railway; supported for one-time setup on other container hosts |
| `RUSHDINO_REMOTE__PUBLIC_URL` | Optional | The address desktops use when it is not the Railway domain (a custom domain) |
| `RUSHDINO_REMOTE__MODE` | Optional | `edge` on Railway by default; `off` closes the remote port (Tailscale only) |
| `TAILSCALE_ENABLED` | Default `false` | `true` also publishes the server on your tailnet (section 4) |
| `TS_AUTHKEY` / `TS_HOSTNAME` | With Tailscale | Tailscale auth key (first boot only) and the tailnet name (default `rushdino`) |
| `LITESTREAM_REPLICA_URL` | Optional | S3 / Railway Bucket URL (e.g. `s3://my-bucket/rushdino/data.db`) for continuous SQLite backup |
| `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY` / `AWS_ENDPOINT_URL_S3` | With Litestream | Credentials for the bucket |

The image already sets `RUSHDINO_HOME=/data/rushdino`, `HOME=/data/home` and `RUSHDINO_BACKUP_BEFORE_MIGRATIONS=1`: before a new version migrates the database, the server copies it to `/data/rushdino/data.db.pre-migrate-<time>` and keeps the newest three copies.

## 3. Connect RushDino Desktop

Install and sign in to the Railway CLI, then run this from a directory linked to the project, service and environment:

```bash
railway ssh -- rushdino connect-code
```

If the code does not include the address desktops should use, supply the generated public domain:

```bash
railway ssh -- rushdino connect-code --url https://<your-generated-domain>.up.railway.app
```

Without a linked CLI context, select the project, service and environment explicitly:

```bash
railway ssh --project <project> --service <service> --environment <environment> -- rushdino connect-code --url https://<your-generated-domain>.up.railway.app
```

In **RushDino Desktop**, choose **Add server**, paste the code and connect. The code works once within 15 minutes; making a newer code retires an unused older one. A connected desktop can also make a code in Settings › Server › Add a computer.

The remote port does not take pairing without a code: a desktop that tries is told to use one. Each desktop gets its own key; `railway ssh -- rushdino devices list` shows them and `rushdino devices revoke <id>` stops one at once. An address that fails to sign in 20 times in 5 minutes waits 15 minutes; Settings › Server lists such addresses in Developer mode while they wait.

To check the setup from inside the service: `railway ssh -- rushdino doctor --remote`.

## 4. Tailscale (optional)

To reach the server only over your tailnet, with no public address:

1. In the [Tailscale admin console](https://login.tailscale.com/admin/dns), turn on **MagicDNS** and **HTTPS certificates**.
2. Create an [auth key](https://login.tailscale.com/admin/settings/keys). A tagged key (for example `tag:rushdino`) keeps the node from expiring; the key is only used on the first boot, after that the node's state lives on the volume.
3. Set `TAILSCALE_ENABLED=true`, `TS_AUTHKEY` and `TS_HOSTNAME`, and leave Public Networking off (or remove the domain).

If the deploy log prints `Serve is not enabled on your tailnet. To enable, visit: …`, open that link once; the server finishes starting by itself. Desktops in the same tailnet connect to `https://<TS_HOSTNAME>.<tailnet>.ts.net` (or press **Find on tailnet**); over Tailscale a desktop may also pair without a code (**Pair server**, then approve the short code it shows with `railway ssh -- rushdino pair approve <CODE>`).

## 5. Shell guard

Bot shells run under Linux Landlock, which keeps the runtime home's credentials, database, update state, remote certificate and browser state out of reach and its configuration read-only. The deploy log says `bot shells run under the Landlock guard`, or warns when the host blocks Landlock; then bot shells run without the OS guard (the file tools still refuse those paths). `rushdino doctor --remote` shows the same.

## 6. Railway template and local Docker

To publish a one-click template from the dashboard, use the settings above: source image `haminhkien98/dinobot:0.1.4`, a volume at `/data`, and a generated domain. Use the Railway CLI to make a connect code; the setup-code variable is ignored on Railway.

[`deploy/docker/compose.yml`](../docker/compose.yml) runs the same image on any Docker host. There the remote port serves HTTPS itself on 28843 with a certificate the server makes on its first start; connect codes carry that certificate's pin, so the desktop checks it before sending anything, with no domain or certificate authority. For a quick test on this computer:

```bash
docker run --rm --name rushdino-dev \
  -p 127.0.0.1:28843:28843 \
  -e RUSHDINO_REMOTE__PUBLIC_URL=https://127.0.0.1:28843 \
  -v rushdino-dev-data:/data \
  ghcr.io/kienhaminh/rushdino-server:latest
docker exec rushdino-dev rushdino connect-code
```

On a VPS publish `28843:28843`, set `RUSHDINO_REMOTE__PUBLIC_URL` to `https://<the host's address>:28843` and open TCP 28843 in its firewall.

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

After the checks pass, the script publishes the numbered tag and compares its registry manifest with the tested image. It then sets the production service’s **Source Image** to that tag, for example `haminhkien98/dinobot:0.1.5`. That change triggers a Railway deployment. Keep Railway image auto-updates disabled if the release command should select each production version. To follow new pushes to `haminhkien98/dinobot:latest`, select that image and enable Railway image auto-updates. Running the numbered release command again will pin the source to its numbered tag. For an operator-triggered deploy from Desktop, see [CLI & server updates](https://docs.rushdino.app/ops/cli).

If the Railway step fails after publication, the numbered image stays on Docker Hub. Retry with the same version and identical image, or select that published tag in **Settings → Source** and deploy the change. To roll back, select the previous published version there. Publish each version from one machine at a time.
