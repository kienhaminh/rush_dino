# Deploying a RushDino Server on Railway

This deploys a single-operator **RushDino** server on Railway with **SQLite on a Railway Volume** and optional **S3-compatible object storage** (Railway Bucket or Cloudflare R2) for media and continuous Litestream backups. RushDino Desktop reaches it at the service's public domain (`https://<name>.up.railway.app`), where Railway's edge serves HTTPS and passes requests to the server's remote port. That port lets in only desktops registered with a one-time connect code, each signing every request with its own key; the operator's API secret and code-less pairing are refused there.

## 1. Create the service

Choose one source:

- **Image (recommended, deploys in seconds):** a Docker Image service with `haminhkien98/dinobot:latest` (`linux/amd64`) and **Image Auto Updates** on: each release then deploys by itself (section 6). A numbered tag such as `haminhkien98/dinobot:0.1.7` pins one release instead.
- **Repository:** a service connected to this repository; `deploy/railway/railway.toml` builds `deploy/railway/Dockerfile` (about five minutes per deploy).

Then in the service settings:

1. **Volume** mounted at `/data`. It holds `/data/rushdino` (the runtime home: `data.db`, `credentials.toml`, configuration) and `/data/home` (HOME: the bots' CLI sign-ins, git config and SSH keys).
2. **Public Networking → Generate Domain.** On Railway the server's remote port listens on `$PORT` (plain HTTP behind the edge), so Railway picks that port as the domain's target. The deploy log prints `RushDino ready for desktops at https://…` once the server knows its domain; redeploy once if it still says there is no public domain.
3. **App Sleeping off**: keeps channels and routines online.
4. **Replicas = 1**: one server per volume.

## 2. Variables

| Variable | Required | Purpose |
| --- | --- | --- |
| `RUSHDINO_INSTALL_CLIS` | Optional, Linux amd64 | Set to `1` to install checksum-pinned Codex, Claude Code, Antigravity (`agy`) and OpenCode at startup. A fresh container downloads the tools to ephemeral storage. Sign-ins stay in `/data/home`. |
| `RUSHDINO_DAILY_BACKUP` | Optional | Set to `1` to keep the latest three verified daily SQLite copies in `/data/rushdino/backups/daily`. The worker checks hourly by UTC date. Losing the volume also loses these copies. Litestream takes precedence when configured. |
| `RUSHDINO_SETUP_CODE` | Not used on Railway | Ignored on Railway; supported for one-time setup on other container hosts |
| `RUSHDINO_REMOTE__PUBLIC_URL` | Optional | The address desktops use when it is not the Railway domain (a custom domain) |
| `RUSHDINO_REMOTE__MODE` | Optional | `edge` on Railway by default; `off` closes the remote port |
| `RUSHDINO_DEPLOY_RAILWAY_TOKEN` | Optional | A Railway project token for this environment. Turns on **Update now** in RushDino Desktop: the server asks Railway to deploy itself again (section 6) |
| `RAILWAY_DEPLOYMENT_DRAINING_SECONDS` | Recommended: `120` | How long Railway waits after SIGTERM before it kills the old deployment. The server waits up to 100 s of it for running turns (`RUSHDINO_SHUTDOWN_DRAIN_SECS`, set by the image) |
| `RUSHDINO_STORAGE__BACKEND` | Default `local` | Set to `s3` to mirror chat uploads and generated images to S3-compatible object storage (Railway Bucket, Cloudflare R2, AWS S3, GCS S3 interop, MinIO) |
| `RUSHDINO_STORAGE__BUCKET` | With `s3` | Target bucket name (also falls back to `AWS_S3_BUCKET_NAME`) |
| `RUSHDINO_STORAGE__ENDPOINT` | With non-AWS S3 | Custom S3 endpoint URL (also falls back to `AWS_ENDPOINT_URL_S3` or `S3_ENDPOINT_URL`) |
| `RUSHDINO_STORAGE__REGION` | Default `auto` | Bucket region (also falls back to `AWS_REGION` / `AWS_DEFAULT_REGION`) |
| `RUSHDINO_STORAGE__PREFIX` | Default `media` | Key prefix inside the bucket for stored media objects |
| `LITESTREAM_REPLICA_URL` | Optional | S3 / Railway Bucket URL (e.g. `s3://my-bucket/rushdino/data.db`) for continuous SQLite backup |
| `AWS_ACCESS_KEY_ID` / `AWS_SECRET_ACCESS_KEY` / `AWS_ENDPOINT_URL_S3` | With S3 / Litestream | Credentials shared by Litestream and `RUSHDINO_STORAGE__BACKEND=s3` (or override storage creds with `RUSHDINO_STORAGE__ACCESS_KEY_ID` / `RUSHDINO_STORAGE__SECRET_ACCESS_KEY`) |

The image sets `RUSHDINO_HOME=/data/rushdino`, `HOME=/data/home` and `RUSHDINO_BACKUP_BEFORE_MIGRATIONS=1`. Before a migration, the server copies the database to `/data/rushdino/backups/db/data.db.pre-migrate-<time>`. It keeps up to three managed copies and expires them after 14 days. Older copies beside the database are left alone and do not count toward this limit.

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

In **RushDino Desktop**, choose **Remote server**, paste the code and connect. The code works once within 15 minutes. Making a new code retires an unused older one. A connected desktop can also make a code in Settings › Server › Add a computer.

The remote port does not take pairing without a code: a desktop that tries is told to use one. Each desktop gets its own key; `railway ssh -- rushdino devices list` shows them and `rushdino devices revoke <id>` stops one at once. An address that fails to sign in 20 times in 5 minutes waits 15 minutes; Settings › Server lists such addresses in Developer mode while they wait.

To check the setup from inside the service: `railway ssh -- rushdino doctor --remote`.

## 4. Shell guard & container hardening

The server container drops all Linux capabilities and sets `--no-new-privs` when transitioning to the unprivileged `rushdino` user (UID `10001`), and skips privilege switching altogether when launched directly as non-root (e.g. Kubernetes `runAsNonRoot: true`). Railway terminates HTTPS at its edge. Each desktop registers with a one-time connect code and signs requests with its own Ed25519 key. Repeated signature failures temporarily block the source IP.

Bot shells run under Linux Landlock, which keeps the runtime home's credentials, database, update state, remote certificate and browser state out of reach and its configuration read-only. The deploy log says `bot shells run under the Landlock guard`, or warns when the host blocks Landlock; then bot shells run without the OS guard (the file tools still refuse those paths). `rushdino doctor --remote` shows the same.

## 5. Railway template and local Docker

To publish a one-click template from the dashboard, use the settings above: source image `haminhkien98/dinobot:latest`, a volume at `/data`, and a generated domain. Use the Railway CLI to make a connect code; the setup-code variable is ignored on Railway.

[`deploy/docker/compose.yml`](../docker/compose.yml) runs the same image on any Docker host. There the remote port serves HTTPS itself on 28843 with a certificate the server makes on its first start; connect codes carry that certificate's pin, so the desktop checks it before sending anything, with no domain or certificate authority. For a quick test on this computer:

```bash
docker run --rm --name rushdino-dev \
  -p 127.0.0.1:28843:28843 \
  -e RUSHDINO_REMOTE__PUBLIC_URL=https://127.0.0.1:28843 \
  -v rushdino-dev-data:/data \
  haminhkien98/dinobot:latest
docker exec rushdino-dev rushdino connect-code
```

On a VPS publish `28843:28843`, set `RUSHDINO_REMOTE__PUBLIC_URL` to `https://<the host's address>:28843` and open TCP 28843 in its firewall.

## 6. Updates

[Dockerfile](Dockerfile) builds from source by default. CI and the dev publisher
select `--target prebuilt` to package verified binaries with the same runtime.
For a private amd64 build, `--build-arg RUSHDINO_BUNDLE_CLIS=1` includes the four
CLIs at build time. To follow public releases on Railway, use the image source
and enable the runtime options above on a release that supports them.

Releases (`vX.Y.Z` tags, [`release-cli.yml`](../../.github/workflows/release-cli.yml)) push `haminhkien98/dinobot:X.Y.Z` and move `haminhkien98/dinobot:latest`. A service on `latest` with Image Auto Updates on deploys each release by itself. On SIGTERM the old server stops taking new turns and waits up to 100 seconds for running ones before it stops, so set `RAILWAY_DEPLOYMENT_DRAINING_SECONDS` to `120`. For controlled upgrades, pin the tested image digest. Railway can advance numbered tags when automatic patch updates are enabled. To roll back after a schema upgrade, restore the matching pre-upgrade backup together with the previous image.

The original 0.2.0 image rejects the 0.1.10 database. Use a build containing the 0.1.10 bridge and rehearse it on an isolated copy first. Earlier Board records, including outstanding tasks, are archived in `board_history` and never scheduled automatically.

RushDino Desktop checks the server's API level when it connects. A server older than the app shows no data in it until it updates, with the image tag to deploy; with auto updates on there is nothing to do but wait for the deploy.

To update from the app instead of waiting, give the server a way to redeploy itself:

1. In the Railway project, open **Settings → Tokens** and create a project token for the environment the service runs in.
2. Add it to the service as `RUSHDINO_DEPLOY_RAILWAY_TOKEN`. Railway already provides `RAILWAY_SERVICE_ID` and `RAILWAY_ENVIRONMENT_ID`.

RushDino Desktop then offers **Update now** when a newer release exists, and on its "Server needs an update" page. After you confirm, the server stops taking new turns, waits for running ones, and asks Railway to deploy the service again (`serviceInstanceDeployV2`), which pulls the current `latest`. A host other than Railway can set `RUSHDINO_DEPLOY_WEBHOOK_URL` (and `RUSHDINO_DEPLOY_WEBHOOK_TOKEN`, sent as `Authorization`) to a deploy hook instead; set only one of the two.

To try a dev build on a test server, publish it from the repository root:

```bash
./scripts/publish-server.sh
```

With no arguments the script builds the committed source from `origin/dev` for `linux/amd64`. It boots the image with a disposable volume, checks `/healthz`, restarts the container and checks that it reopened the same SQLite file. It then pushes `haminhkien98/dinobot:dev-<commit>` and compares the registry manifest with the tested image. This default mode leaves `latest`, numbered tags and deployments unchanged. Select the dev tag on the test service yourself. To run only the local checks, use `./scripts/publish-server.sh --no-push`. The script needs Git, Python 3, curl and Docker Buildx with push access to `haminhkien98/dinobot`.
