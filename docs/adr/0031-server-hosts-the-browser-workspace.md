# The server hosts the browser workspace for headless installs

Status: accepted.

## Context

A headless Linux server installs one `rushdino` binary and has no Bun. The
browser workspace needed the Bun gateway (`web/server.mjs`), which binds
loopback and refuses every `Host` but `localhost`/`127.0.0.1`, so a server
reached over SSH or Tailscale had no web UI.

## Decision

- **One binary.** The server embeds `web/dist` at build time (`crates/server/build.rs`)
  and serves it on its own listener when `web.enabled` is set: `127.0.0.1:28848` by
  default. `web.assets_dir` serves a build from disk instead. Releases build the
  frontend before the binary.
- **The listener is the gateway.** It applies the gateway's checks: `Host` must be
  `localhost:<port>`, `127.0.0.1:<port>` or a name in `web.allowed_hosts`; an
  `Origin` must be that same host over HTTP or HTTPS; `Sec-Fetch-Site` must be
  same-origin or none; writes need a same-origin `Origin`. Admitted `/api/*`
  requests lose any `Authorization` or task token and run as the operator, as a
  signed gateway request does. The API listener keeps requiring HMAC when enabled.
- **Tailscale is the login, and the only way in.** The workspace has no login of
  its own. `rushdino init --web` refuses to turn it on unless `tailscale` runs and
  the machine has a MagicDNS name; it then adds that name to `web.allowed_hosts`
  and runs `tailscale serve --bg --https=443 http://127.0.0.1:<port>`. There is no
  loopback-only mode for remote use: an SSH tunnel would work, but it leaves each
  operator to get forwarding and ports right, so the CLI does not offer it. The
  listener binds only loopback or Tailscale addresses. Tailscale Serve keeps the
  browser's `Host`; requests marked `Tailscale-Funnel-Request` are refused, so
  Funnel never exposes it. Tailnet ACLs decide who reaches it.
- **Off by default.** `rushdino init` asks on a terminal; `--web`/`--no-web` decide
  without one.

## Consequences

- Anyone the tailnet ACL lets reach the machine has operator authority; restrict
  the ACL to your own devices.
- All tailnet traffic arrives from `tailscaled` on loopback, so it shares one rate
  limit bucket.
- The Bun gateway stays for frontend development and for a desktop-launched backend.
